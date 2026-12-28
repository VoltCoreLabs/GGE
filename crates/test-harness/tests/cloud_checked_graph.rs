#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP cloud march/resolve graph: private paired current/prior
//! volume+camera proof, explicit world rays and independent f64 volume oracle.
//! No game, physical GPU timings, released shader compiler or owner ACK claim.
#[path = "native_profile_support/mod.rs"]
mod native_profile_support;
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, resources::*};
use gge_shader_pack::cloud::{
    Ray, Settings, temporal,
    weather::{self, Blend, CoverageScale, Parameters, Profile},
};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{IUnknown, Interface, PCSTR, s},
};
#[path = "cloud_checked_graph/jitter.rs"]
mod jitter_fixture;
#[path = "cloud_checked_graph/reduced.rs"]
mod reduced_fixture;
const W: u32 = 17;
const H: u32 = 13;
const PIXELS: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const COLD: PlanId = PlanId(1);
const WARM: PlanId = PlanId(2);
const HDR: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const RAYS: Shape = Shape {
    domain: Domain::CloudRayDepth,
    ..HDR
};
const MARCH_COLOR: Shape = Shape {
    domain: Domain::CloudMarchColor,
    ..HDR
};
const SCATTER: Shape = Shape {
    domain: Domain::CloudScatterT,
    ..HDR
};
const GEOMETRY: Shape = Shape {
    domain: Domain::CloudGeometry,
    ..HDR
};
const DIAG: Shape = Shape {
    domain: Domain::CloudTemporalDiagnostic,
    ..HDR
};
const MARCH: &str = include_str!("../../../shaders/cloud/cloud_temporal_march_cs.hlsl");
const VOLUME: &str = include_str!("../../../shaders/cloud/cloud_volume_cs.hlsl");
const RESOLVE: &str = include_str!("../../../shaders/cloud/cloud_temporal_resolve_cs.hlsl");
const fn resource(id: u16, shape: Shape, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape,
        storage,
    }
}
const fn port(id: u16, shape: Shape) -> Port {
    Port {
        id: ResourceId(id),
        expected: shape,
    }
}
const DECL: [Resource; 10] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, RAYS, Storage::Input { backing: 101 }),
    resource(2, MARCH_COLOR, Storage::Retained),
    resource(3, SCATTER, Storage::Retained),
    resource(4, GEOMETRY, Storage::NextHistory),
    resource(5, HDR, Storage::Retained),
    resource(6, SCATTER, Storage::NextHistory),
    resource(7, DIAG, Storage::Retained),
    resource(8, SCATTER, Storage::PreviousHistory { backing: 102 }),
    resource(9, GEOMETRY, Storage::PreviousHistory { backing: 103 }),
];
const HISTORY: [HistoryLink; 2] = [
    HistoryLink {
        key: HistoryKey(1),
        previous: ResourceId(8),
        next: ResourceId(6),
    },
    HistoryLink {
        key: HistoryKey(2),
        previous: ResourceId(9),
        next: ResourceId(4),
    },
];
fn plan(which: PlanId, alternate: bool, orphan: bool) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let mut decl = DECL.to_vec();
    if alternate {
        decl.push(resource(10, RAYS, Storage::Input { backing: 104 }));
    }
    let march_read = [port(0, HDR), port(1, RAYS)];
    let march_write = [port(2, MARCH_COLOR), port(3, SCATTER), port(4, GEOMETRY)];
    let cold = [
        port(0, HDR),
        port(if alternate { 10 } else { 1 }, RAYS),
        port(3, SCATTER),
        port(4, GEOMETRY),
    ];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        cold[3],
        port(8, SCATTER),
        port(9, GEOMETRY),
    ];
    let resolve_write = [port(5, HDR), port(6, SCATTER), port(7, DIAG)];
    let mut passes = vec![Pass {
        id: PassId(10),
        name: "actual owned weather volume optical march",
        reads: &march_read,
        writes: &march_write,
        after: &[],
        variants: active,
    }];
    if !orphan {
        passes.extend([
            Pass {
                id: PassId(20),
                name: "owned cold cloud no previous history",
                reads: &cold,
                writes: &resolve_write,
                after: &[],
                variants: Variants::only(v(1)),
            },
            Pass {
                id: PassId(21),
                name: "owned warm exact cloud history",
                reads: &warm,
                writes: &resolve_write,
                after: &[],
                variants: Variants::only(v(2)),
            },
        ]);
    }
    let (mode, export): (_, &[_]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else if orphan {
        (Mode::Execute, &[])
    } else {
        (Mode::Execute, &[ResourceId(5)])
    };
    let compiled = compile(&decl, &passes, export, v(which.0)).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: export,
            history: &HISTORY,
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![
        plan(OFF, false, false),
        plan(COLD, false, false),
        plan(WARM, false, false),
    ]
}
fn device() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
        .unwrap();
    }
    let d = d.unwrap();
    assert_eq!(unsafe { d.GetFeatureLevel() }, D3D_FEATURE_LEVEL_11_0);
    (d, c.unwrap())
}
fn id<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn compile_native(source: &str, entry: PCSTR, profile: PCSTR) -> Vec<u8> {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("owned-cloud-graph.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            profile,
            D3DCOMPILE_ENABLE_STRICTNESS
                | D3DCOMPILE_OPTIMIZATION_LEVEL3
                | D3DCOMPILE_WARNINGS_ARE_ERRORS,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
    };
    if let Err(e) = result {
        let detail = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual strict cloud shader compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(bytes.len() <= 1024 * 1024 && bytes.starts_with(b"DXBC"));
    bytes.to_vec()
}
fn reflection(bytes: &[u8]) -> (ID3D11ShaderReflection, D3D11_SHADER_DESC) {
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap();
    }
    assert!(!raw.is_null());
    let r = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe {
        r.GetDesc(&mut desc).unwrap();
    }
    (r, desc)
}
fn compute(
    device: &ID3D11Device,
    source: &str,
    entry: PCSTR,
    reads: &[&str],
    writes: &[&str],
    cb_size: Option<u32>,
) -> ID3D11ComputeShader {
    assert!(!source.contains("#include"));
    let bytes = compile_native(source, entry, s!("cs_5_0"));
    compute_bytes(device, &bytes, reads, writes, cb_size)
}
fn compute_bytes(
    device: &ID3D11Device,
    bytes: &[u8],
    reads: &[&str],
    writes: &[&str],
    cb_size: Option<u32>,
) -> ID3D11ComputeShader {
    let (r, desc) = reflection(bytes);
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (
            0x0005_0050,
            u32::from(cb_size.is_some()),
            (reads.len() + writes.len() + usize::from(cb_size.is_some())) as u32
        )
    );
    if let Some(size) = cb_size {
        let cb = unsafe { r.GetConstantBufferByIndex(0).expect("actual b0") };
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut bd).unwrap();
        }
        assert_eq!(bd.Size, size);
    }
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!((x, y, z), (8, 8, 1));
    let (mut seen_r, mut seen_w, mut seen_cb) = (0u32, 0u32, false);
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        match b.Type {
            D3D_SIT_CBUFFER => {
                assert!(cb_size.is_some() && !seen_cb && b.BindPoint == 0);
                seen_cb = true;
            }
            D3D_SIT_TEXTURE | D3D_SIT_UAV_RWTYPED => {
                let (slots, seen) = if b.Type == D3D_SIT_TEXTURE {
                    (reads, &mut seen_r)
                } else {
                    (writes, &mut seen_w)
                };
                let slot = b.BindPoint as usize;
                assert!(slot < slots.len() && *seen & (1 << slot) == 0);
                assert_eq!(unsafe { b.Name.to_string().unwrap() }, slots[slot]);
                assert_eq!(
                    (b.Dimension, b.ReturnType),
                    (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
                );
                *seen |= 1 << slot;
            }
            _ => panic!("unqualified actual cloud resource"),
        }
    }
    assert_eq!(
        (seen_r, seen_w, seen_cb),
        (
            (1 << reads.len()) - 1,
            (1 << writes.len()) - 1,
            cb_size.is_some()
        )
    );
    let mut cs = None;
    unsafe {
        device
            .CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
            .unwrap();
    }
    cs.unwrap()
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
fn input(d: &ID3D11Device, pixels: &[[f32; 4]]) -> Input {
    assert_eq!(pixels.len(), PIXELS);
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: W * 16,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )
        .unwrap();
    }
    let texture = texture.unwrap();
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn read_floats(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    channels: usize,
) -> Vec<f32> {
    read_floats_extent(d, c, t, channels, [W, H])
}
fn read_floats_extent(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    channels: usize,
    extent: [u32; 2],
) -> Vec<f32> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut desc);
    }
    assert_eq!((desc.Width, desc.Height), (extent[0], extent[1]));
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut stage = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut stage)).unwrap();
    }
    let stage = stage.unwrap();
    let row = extent[0] as usize * channels;
    let mut floats = vec![0f32; row * extent[1] as usize];
    unsafe {
        c.CopyResource(&stage, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch as usize >= row * 4);
        for y in 0..extent[1] as usize {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                floats.as_mut_ptr().add(y * row).cast(),
                row * 4,
            );
        }
        c.Unmap(&stage, 0);
    }
    floats
}
fn texture(a: &OwnedResources, t: Ticket) -> &ID3D11Texture2D {
    match a.view(t).unwrap().native {
        NativeView::Texture { texture, .. } | NativeView::Depth { texture, .. } => texture,
        _ => panic!(),
    }
}
fn four(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<[f32; 4]> {
    read_floats(d, c, t, 4).as_chunks::<4>().0.to_vec()
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 2],
    ts: [Ticket; 8],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    let previous = 1 - current;
    plan.resources()
        .iter()
        .map(|p| {
            let (declared_backing, source) = match p.resource.id.0 {
                x @ 0..=1 => (
                    Some(100 + u64::from(x)),
                    Source::Input {
                        texture: &inputs[x as usize].texture,
                        srv: &inputs[x as usize].srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                2 => (None, Source::Arena { ticket: ts[4] }),
                3 => (None, Source::Arena { ticket: ts[5] }),
                4 => (
                    None,
                    Source::Arena {
                        ticket: ts[current],
                    },
                ),
                5 => (None, Source::Arena { ticket: ts[6] }),
                6 => (
                    None,
                    Source::Arena {
                        ticket: ts[2 + current],
                    },
                ),
                7 => (None, Source::Arena { ticket: ts[7] }),
                8 => (
                    Some(102),
                    Source::Arena {
                        ticket: ts[2 + previous],
                    },
                ),
                9 => (
                    Some(103),
                    Source::Arena {
                        ticket: ts[previous],
                    },
                ),
                _ => panic!(),
            };
            NativeBinding {
                id: p.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn state(c: &ID3D11DeviceContext) -> ([usize; 6], usize, usize) {
    let mut srvs: [Option<ID3D11ShaderResourceView>; 6] = std::array::from_fn(|_| None);
    let (mut cs, mut ps) = (None, None);
    unsafe {
        c.CSGetShaderResources(0, Some(&mut srvs));
        c.CSGetShader(&mut cs, None, None);
        c.PSGetShader(&mut ps, None, None);
    }
    let i = |x: Option<&ID3D11ShaderResourceView>| x.map_or(0, id);
    (
        srvs.each_ref().map(|s| i(s.as_ref())),
        cs.as_ref().map_or(0, id),
        ps.as_ref().map_or(0, id),
    )
}

type Image = Vec<[f32; 4]>;
const SKY: f32 = 100000.;
fn camera(x: f32) -> CloudCamera {
    CloudCamera {
        origin: [x, 0., 0.],
        right: [1., 0., 0.],
        up: [0., 1., 0.],
        forward: [0., 0., 1.],
        tan_half_fov: [0.35, 0.35],
    }
}
fn params(camera: CloudCamera, time: f32, fraction: f32) -> Parameters {
    Parameters {
        cloud: Settings {
            origin: camera.origin,
            time_seconds: time,
            box_min: [-30., -12., 8.],
            extinction_per_meter: 0.065,
            box_max: [30., 12., 24.],
            variation: 0.35,
            wind: [1., 0.],
            noise_scale: 0.05,
            sun_direction: [0., 1., 0.],
            anisotropy: 0.2,
            sun_radiance: [0.9, 0.7, 0.5],
            ambient: [0.1, 0.2, 0.3],
            steps: 32,
            seed: 21,
        },
        weather: Blend {
            from: Profile::Overcast,
            to: Profile::Storm,
            fraction,
        },
    }
}
fn rays(camera: CloudCamera, changed: bool) -> Image {
    (0..PIXELS)
        .map(|i| {
            let (x, y) = (i % W as usize, i / W as usize);
            let px =
                (2. * (x as f64 + 0.5) / f64::from(W) - 1.) * f64::from(camera.tan_half_fov[0]);
            let py =
                (1. - 2. * (y as f64 + 0.5) / f64::from(H)) * f64::from(camera.tan_half_fov[1]);
            let norm = (px * px + py * py + 1.).sqrt();
            let end = if x == 0 || (changed && x == 2) {
                5.
            } else if !changed && x == 1 {
                15.
            } else {
                SKY
            };
            [
                (px / norm) as f32,
                (py / norm) as f32,
                (1. / norm) as f32,
                end,
            ]
        })
        .collect()
}
fn base_image() -> Image {
    (0..PIXELS)
        .map(|i| {
            [
                0.32 + (i % 17) as f32 * 0.02,
                0.55 + (i % 13) as f32 * 0.01,
                0.85,
                0.2 + (i % 5) as f32 * 0.15,
            ]
        })
        .collect()
}
fn resolve_wire(camera: CloudCamera, time: f32, previous: Option<(CloudCamera, f32)>) -> [u8; 112] {
    let (old, old_time) = previous.unwrap_or((camera, time));
    let [x, y, z] = camera.origin;
    let [ox, oy, oz] = old.origin;
    let [rx, ry, rz] = old.right;
    let [ux, uy, uz] = old.up;
    let [fx, fy, fz] = old.forward;
    let weight = if previous.is_some() { 0.75 } else { 0. };
    let fs = [
        x,
        y,
        z,
        0.,
        ox,
        oy,
        oz,
        old.tan_half_fov[0],
        rx,
        ry,
        rz,
        old.tan_half_fov[1],
        ux,
        uy,
        uz,
        weight,
        fx,
        fy,
        fz,
        0.,
        time - old_time,
        0.,
        0.,
        0.,
    ];
    let mut bytes = [0u8; 112];
    for (dst, value) in bytes[..96].as_chunks_mut::<4>().0.iter_mut().zip(fs) {
        *dst = value.to_le_bytes();
    }
    for (dst, value) in
        bytes[96..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([W, H, u32::from(previous.is_some()), 0])
    {
        *dst = value.to_le_bytes();
    }
    bytes
}
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn lattice(seed: u32, cell: [i32; 3]) -> f64 {
    let mut h = seed
        ^ (cell[0] as u32).wrapping_mul(0x9e3779b9)
        ^ (cell[1] as u32).wrapping_mul(0x85ebca6b)
        ^ (cell[2] as u32).wrapping_mul(0xc2b2ae35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    f64::from(h >> 8) / 16777215.
}
fn noise(seed: u32, p: [f64; 3]) -> f64 {
    let floor = p.map(f64::floor);
    let cell = floor.map(|x| x as i32);
    let t: [f64; 3] = std::array::from_fn(|i| smooth(p[i] - floor[i]));
    let mut value = 0.;
    for z in 0..=1 {
        for y in 0..=1 {
            for x in 0..=1 {
                let w = |k: usize, n: i32| if n == 0 { 1. - t[k] } else { t[k] };
                value += lattice(seed, [cell[0] + x, cell[1] + y, cell[2] + z])
                    * w(0, x)
                    * w(1, y)
                    * w(2, z);
            }
        }
    }
    value
}
// Independently integrate an extinction-weighted optical distance. The existing
// f64 weather reference additionally determines transmittance and radiance.
fn geometry_reference(p: Parameters, coverage: CoverageScale, ray: Ray) -> [f64; 4] {
    let s = p.cloud;
    let d = ray.direction.map(f64::from);
    let o = s.origin.map(f64::from);
    let (mut begin, mut end) = (0f64, f64::from(ray.opaque_distance));
    for k in 0..3 {
        let (a, b) = (f64::from(s.box_min[k]), f64::from(s.box_max[k]));
        if d[k] == 0. {
            if o[k] < a || o[k] > b {
                return [0., 0., 0., -1.];
            }
        } else {
            let x = (a - o[k]) / d[k];
            let y = (b - o[k]) / d[k];
            begin = begin.max(x.min(y));
            end = end.min(x.max(y));
        }
        if end <= begin {
            return [0., 0., 0., -1.];
        }
    }
    let step = (end - begin) / f64::from(s.steps);
    let mut controls = p.weather.controls().unwrap();
    // Independently apply the requested normalized multiplier to the single
    // weather lane, rather than deriving expected coverage from uploaded bytes.
    controls[0] *= coverage.value();
    let [coverage, gain, feather, taper] = controls.map(f64::from);
    let (mut optical, mut moment) = (0., 0.);
    for i in 0..s.steps {
        let t = begin + (f64::from(i) + 0.5) * step;
        let world: [f64; 3] = std::array::from_fn(|k| o[k] + d[k] * t);
        let wind = [s.wind[0], 0., s.wind[1]].map(f64::from);
        let q: [f64; 3] = std::array::from_fn(|k| {
            (world[k] - wind[k] * f64::from(s.time_seconds)) * f64::from(s.noise_scale)
        });
        let broad = noise(s.seed, [q[0] * 0.25, 11., q[2] * 0.25]);
        let mask = smooth((broad - (1. - coverage)) / feather);
        let height = ((world[1] - f64::from(s.box_min[1]))
            / f64::from(s.box_max[1] - s.box_min[1]))
        .clamp(0., 1.);
        let vertical = smooth(height / taper) * smooth((1. - height) / taper);
        let detail = 1. - f64::from(s.variation) * (1. - smooth((noise(s.seed, q) - 0.2) / 0.6));
        let dt = f64::from(s.extinction_per_meter) * gain * mask * vertical * detail * step;
        optical += dt;
        moment += t * dt;
    }
    let centroid = if optical > 1e-5 {
        (moment / optical).clamp(begin, end)
    } else {
        0.
    };
    [centroid, begin, end, f64::from(ray.opaque_distance)]
}
fn near(actual: f32, want: f64, tolerance: f64, label: &str, i: usize, k: usize) {
    assert!(
        (f64::from(actual) - want).abs() <= tolerance,
        "{label} pixel {i} channel {k}: {actual} != {want}"
    );
}
fn actual_geometry_valid(g: [f32; 4]) -> bool {
    g.into_iter().all(f32::is_finite)
        && g[0] > 0.
        && g[1] >= 0.
        && g[0] >= g[1]
        && g[2] >= g[0]
        && g[2] > g[1]
        && g[3] >= g[2]
        && g[3] <= SKY
}
#[derive(Clone)]
struct Previous {
    camera: CloudCamera,
    time: f32,
    scatter: Image,
    geometry: Image,
}
fn temporal_reference(
    i: usize,
    camera: CloudCamera,
    time: f32,
    ray: &Image,
    fresh: &Image,
    geom: &Image,
    prior: Option<&Previous>,
) -> ([f64; 4], [f32; 4]) {
    let original = fresh[i].map(f64::from);
    let fallback = |reason| (original, [0., -1., -1., reason]);
    let Some(prior) = prior else {
        return fallback(0.);
    };
    if ray[i][3] != SKY
        || !actual_geometry_valid(geom[i])
        || geom[i][3] != SKY
        || fresh[i][3] >= 0.9999
    {
        return fallback(1.);
    }
    let adv = [f64::from(time - prior.time), 0., 0.];
    let r: [f64; 3] = std::array::from_fn(|k| {
        f64::from(camera.origin[k]) + f64::from(ray[i][k]) * f64::from(geom[i][0])
            - adv[k]
            - f64::from(prior.camera.origin[k])
    });
    let dot = |v: [f32; 3]| {
        r.into_iter()
            .zip(v)
            .map(|(x, y)| x * f64::from(y))
            .sum::<f64>()
    };
    let z = dot(prior.camera.forward);
    if z <= 0. {
        return fallback(2.);
    }
    let uv = [
        0.5 + 0.5 * dot(prior.camera.right) / (z * f64::from(prior.camera.tan_half_fov[0])),
        0.5 - 0.5 * dot(prior.camera.up) / (z * f64::from(prior.camera.tan_half_fov[1])),
    ];
    if uv.into_iter().any(|v| !(0.0..1.0).contains(&v)) {
        return fallback(2.);
    }
    let x = (uv[0] * f64::from(W)) as usize;
    let y = (uv[1] * f64::from(H)) as usize;
    let j = y * W as usize + x;
    let old = prior.scatter[j];
    let old_geom = prior.geometry[j];
    let expected = r.into_iter().map(|x| x * x).sum::<f64>().sqrt();
    if !actual_geometry_valid(old_geom)
        || old_geom[3] != SKY
        || old[3] >= 0.9999
        || (expected - f64::from(old_geom[0])).abs() > 2f64.max(0.025 * expected)
        || (f64::from(old[3]) - original[3]).abs() > 0.15
    {
        return fallback(3.);
    }
    let (mut lo, mut hi) = (original, original);
    let (cx, cy) = (i % W as usize, i / W as usize);
    for yy in cy.saturating_sub(1)..=(cy + 1).min(H as usize - 1) {
        for xx in cx.saturating_sub(1)..=(cx + 1).min(W as usize - 1) {
            let q = yy * W as usize + xx;
            if geom[q][3] != SKY || ray[q][3] != SKY {
                continue;
            }
            for k in 0..4 {
                lo[k] = lo[k].min(f64::from(fresh[q][k]));
                hi[k] = hi[k].max(f64::from(fresh[q][k]));
            }
        }
    }
    let resolved =
        std::array::from_fn(|k| 0.25 * original[k] + 0.75 * f64::from(old[k]).clamp(lo[k], hi[k]));
    (resolved, [0.75, x as f32, y as f32, 4.])
}
struct Observation {
    march: Image,
    fresh: Image,
    geometry: Image,
    output: Image,
    resolved: Image,
    diag: Image,
}
fn observe(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    ts: [Ticket; 8],
    current: usize,
) -> Observation {
    let get = |i: usize| four(d, c, texture(arena, ts[i]));
    Observation {
        march: get(4),
        fresh: get(5),
        geometry: get(current),
        output: get(6),
        resolved: get(2 + current),
        diag: get(7),
    }
}
fn check(
    o: &Observation,
    p: Parameters,
    coverage: CoverageScale,
    c: CloudCamera,
    rays: &Image,
    source: &Image,
    prior: Option<&Previous>,
) -> [usize; 4] {
    let (mut cloud, mut accepted, mut blended, mut rejected) = (0, 0, 0, 0);
    for i in 0..PIXELS {
        let [x, y, z, opaque] = rays[i];
        let ray = Ray {
            direction: [x, y, z],
            opaque_distance: opaque,
        };
        let expected = weather::reference_with_coverage(p, coverage, ray, source[i]).unwrap();
        let g = geometry_reference(p, coverage, ray);
        let mut st = [
            expected.scatter[0],
            expected.scatter[1],
            expected.scatter[2],
            expected.transmittance,
        ];
        // Independent source inputs are finite and normal; preserve exact source alpha.
        for k in 0..4 {
            near(o.march[i][k], expected.color[k], 2e-3, "march color", i, k);
            near(o.fresh[i][k], st[k], 2e-3, "fresh optics", i, k);
            near(o.geometry[i][k], g[k], 3e-3, "optical geometry", i, k);
        }
        assert_eq!(o.march[i][3].to_bits(), source[i][3].to_bits());
        assert_eq!(o.output[i][3].to_bits(), source[i][3].to_bits());
        if expected.transmittance < 0.999 {
            cloud += 1;
        }
        if opaque == 5. {
            assert_eq!(o.geometry[i], [0., 0., 0., -1.]);
            assert_eq!(o.march[i], source[i]);
            assert_eq!(o.output[i], source[i]);
        }
        let (resolved, diag) = temporal_reference(
            i,
            c,
            p.cloud.time_seconds,
            rays,
            &o.fresh,
            &o.geometry,
            prior,
        );
        assert_eq!(o.diag[i], diag, "temporal admission pixel {i}");
        if diag[3] == 4. {
            accepted += 1;
            if (0..4).any(|k| (resolved[k] - f64::from(o.fresh[i][k])).abs() > 1e-5) {
                blended += 1;
            }
        }
        if diag[3] == 3. {
            rejected += 1;
        }
        if opaque != SKY {
            assert_eq!(o.resolved[i], o.fresh[i]);
        }
        for (k, expected) in resolved.into_iter().enumerate() {
            near(o.resolved[i][k], expected, 2e-5, "resolve optics", i, k);
        }
        st = resolved;
        for k in 0..3 {
            near(
                o.output[i][k],
                st[3] * f64::from(source[i][k]) + st[k],
                2e-5,
                "resolved composition",
                i,
                k,
            );
        }
    }
    [cloud, accepted, blended, rejected]
}

#[test]
fn actual_warp_cloud_march_and_temporal_graph_preserve_source_and_exact_history() {
    run_midpoint_cloud();
    jitter_fixture::run();
}
#[inline(never)]
fn run_midpoint_cloud() {
    let (d, c) = device();
    let (_foreign_device, foreign_context) = device();
    let source = base_image();
    let base = input(&d, &source);
    let cameras = [camera(0.), camera(0.125), camera(0.25)];
    let times = [0., 0.1, 0.2];
    let parameters =
        std::array::from_fn::<_, 3, _>(|i| params(cameras[i], times[i], 0.3 + 0.05 * i as f32));
    let ray_charts = std::array::from_fn::<_, 3, _>(|i| rays(cameras[i], i == 2));
    let ray_inputs = ray_charts.each_ref().map(|pixels| input(&d, pixels));
    let host = input(&d, &vec![[0.125, 0.25, 0.75, 1.]; PIXELS]);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 9]).unwrap() else {
        panic!()
    };
    let ts: [Ticket; 8] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let wrong_previous = arena.ticket(set, 8).unwrap();
    let epoch = GraphEpoch {
        device_owner: 91,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let expanded = MARCH.replacen("#include \"cloud_volume_cs.hlsl\"", VOLUME, 1);
    let march = compute(
        &d,
        &expanded,
        s!("CSCloudTemporalMarch"),
        &["Background", "RayDepth"],
        &["Composite", "ScatterT", "CloudGeometry"],
        Some(144),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSCloudTemporalResolve"),
        &[
            "Background",
            "RayDepth",
            "CurrentScatterT",
            "CurrentGeometry",
            "PreviousScatterT",
            "PreviousGeometry",
        ],
        &["Composite", "ResolvedScatterT", "Diagnostic"],
        Some(112),
    );
    assert!(matches!(
        unsafe { CloudTemporalConstants::new(&c, epoch, [0, H]) },
        Err(CloudControlError::InvalidExtent)
    ));
    let controls = unsafe { CloudTemporalConstants::new(&c, epoch, [W, H]) }.unwrap();
    let independent = unsafe { CloudTemporalConstants::new(&c, epoch, [W, H]) }.unwrap();
    let recipes = |resolve_controls| {
        [
            PassRecipe::CloudTemporalMarch(CloudRecipe {
                plan: COLD,
                pass: PassId(10),
                shader: &march,
                constants: &controls,
            }),
            PassRecipe::CloudTemporalResolve(CloudRecipe {
                plan: COLD,
                pass: PassId(20),
                shader: &resolve,
                constants: resolve_controls,
            }),
            PassRecipe::CloudTemporalMarch(CloudRecipe {
                plan: WARM,
                pass: PassId(10),
                shader: &march,
                constants: &controls,
            }),
            PassRecipe::CloudTemporalResolve(CloudRecipe {
                plan: WARM,
                pass: PassId(21),
                shader: &resolve,
                constants: resolve_controls,
            }),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes(&independent)) },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(COLD, true, false)],
                &recipes(&controls)[..2],
            )
        },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(COLD, false, true)],
                &recipes(&controls)[..1],
            )
        },
        Err(GraphError::RecipeCount)
    ));
    let mut generic = recipes(&controls);
    generic[0] = PassRecipe::Compute(ComputeRecipe {
        plan: COLD,
        pass: PassId(10),
        shader: &march,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &generic) },
        Err(GraphError::InvalidRecipe(COLD, PassId(10)))
    ));
    let qualified = recipes(&controls);
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &qualified) }.unwrap();
    let mut rival = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &qualified) }.unwrap();
    unsafe {
        c.CSSetShader(&resolve, None);
        c.CSSetShaderResources(
            0,
            Some(&std::array::from_fn::<_, 6, _>(|_| Some(host.srv.clone()))),
        );
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    let before = state(&c);
    let high = || {
        let mut old = [None];
        unsafe {
            c.PSGetShaderResources(127, Some(&mut old));
        }
        old[0].as_ref().map(id)
    };
    assert_eq!(high(), Some(id(&host.srv)));
    let assert_state = || {
        assert_eq!(state(&c), before);
        assert_eq!(high(), Some(id(&host.srv)));
    };
    for t in ts.into_iter().chain([wrong_previous]) {
        let NativeView::Texture { uav: Some(uav), .. } = arena.view(t).unwrap().native else {
            panic!()
        };
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[17., 18., 19., 0.25]);
        }
    }
    let all = || ts.map(|t| four(&d, &c, texture(&arena, t)));
    let poison = all();
    let wire = parameters[0].constants([W, H]).unwrap();
    let resolve0 = resolve_wire(cameras[0], times[0], None);
    let initial = bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        1,
        [&base, &ray_inputs[0]],
        ts,
        0,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &initial) },
        Err(GraphError::StaleCloudTemporalControls(COLD))
    ));
    assert_eq!(
        unsafe { controls.update(&foreign_context, epoch, 1, &wire, &resolve0, cameras[0]) },
        Err(CloudControlError::ForeignContext)
    );
    assert_eq!(all(), poison);
    assert_state();
    let mut prior = None; // counts are actual readback checks, not performance
    for i in 0..3 {
        let submission = i as u64 + 1;
        let current = i % 2;
        let plan_id = if i == 0 { COLD } else { WARM };
        let volume = parameters[i].constants([W, H]).unwrap();
        let r = resolve_wire(
            cameras[i],
            times[i],
            i.checked_sub(1).map(|p| (cameras[p], times[p])),
        );
        unsafe { controls.update(&c, epoch, submission, &volume, &r, cameras[i]) }.unwrap();
        let b = bindings(
            graph.plan(plan_id).unwrap(),
            epoch,
            submission,
            [&base, &ray_inputs[i]],
            ts,
            current,
        );
        if i == 0 {
            // Actual same native COM input behind two declared owned ports is
            // not two independent producer loans, despite matching extent.
            let mut bad = b.clone();
            let base_source = bad.iter().find(|p| p.id == ResourceId(0)).unwrap().source;
            bad.iter_mut()
                .find(|p| p.id == ResourceId(1))
                .unwrap()
                .source = base_source;
            assert!(matches!(
                unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &bad) },
                Err(GraphError::Logical(ExecutionError::Aliased(..)))
            ));
            assert_eq!(all(), poison);
            assert_eq!(graph.issued_dispatches(), 0);
            assert_state();
        }
        if i == 1 {
            let preserved = all();
            // Exact prior camera and same real control bytes are insufficient
            // to transfer prior output authority to another graph session.
            let rb = bindings(
                rival.plan(WARM).unwrap(),
                epoch,
                submission,
                [&base, &ray_inputs[i]],
                ts,
                current,
            );
            assert!(matches!(
                unsafe { rival.execute_frame(WARM, epoch, submission, Some(&arena), &rb) },
                Err(GraphError::StaleCloudTemporalControls(WARM))
            ));
            let mut bad = b.clone();
            let g = bad.iter_mut().find(|p| p.id == ResourceId(9)).unwrap();
            g.source = Source::Arena {
                ticket: wrong_previous,
            };
            assert!(matches!(
                unsafe { graph.execute_frame(WARM, epoch, submission, Some(&arena), &bad) },
                Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                    HistoryKey(2)
                )))
            ));
            assert_eq!(all(), preserved);
            assert_state();
        }
        let receipt =
            unsafe { graph.execute_frame(plan_id, epoch, submission, Some(&arena), &b) }.unwrap();
        assert_eq!(receipt.logical().submission(), submission);
        assert!(!receipt.logical().bypass());
        assert_eq!(receipt.exports().len(), 1);
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[6]))
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (submission * 2, 0)
        );
        let output = observe(&d, &c, &arena, ts, current);
        let [cloud, accepted, blend, reject] = check(
            &output,
            parameters[i],
            CoverageScale::FULL,
            cameras[i],
            &ray_charts[i],
            &source,
            prior.as_ref(),
        );
        assert!(cloud > PIXELS / 2);
        if i == 0 {
            assert_eq!([accepted, blend, reject], [0, 0, 0]);
            reduced_fixture::run(
                &d,
                &c,
                reduced_fixture::Probe {
                    inputs: [&base, &ray_inputs[i]],
                    source: &source,
                    rays: &ray_charts[i],
                    camera: cameras[i],
                    params: parameters[i],
                    old: &output,
                },
            );
            assert!((0..H as usize).any(|y| output.fresh[y * W as usize + 1][3] < 0.999));
            // The identical already-consumed native COLD upload cannot drive
            // a new graph session, even with exact valid current bindings.
            let preserved = all();
            let same_cold = bindings(
                rival.plan(COLD).unwrap(),
                epoch,
                submission,
                [&base, &ray_inputs[i]],
                ts,
                current,
            );
            assert!(matches!(
                unsafe { rival.execute_frame(COLD, epoch, submission, Some(&arena), &same_cold) },
                Err(GraphError::StaleCloudTemporalControls(COLD))
            ));
            assert_eq!(rival.issued_dispatches(), 0);
            assert_eq!(all(), preserved);
            assert_state();
        } else {
            assert!(
                accepted > PIXELS / 2 && blend > 0,
                "actual nonzero temporal contribution: {accepted}/{blend}"
            );
        }
        if i == 2 {
            assert!(reject > 0, "revealed prior foreground must reject");
            assert!((0..H as usize).any(|y| output.diag[y * W as usize + 1][3] == 3.));
        }
        prior = Some(Previous {
            camera: cameras[i],
            time: times[i],
            scatter: output.resolved,
            geometry: output.geometry,
        });
        assert_eq!(four(&d, &c, &base.texture), source);
        assert_eq!(four(&d, &c, &ray_inputs[i].texture), ray_charts[i]);
        assert_state();
    }
    assert_eq!(rival.issued_dispatches(), 0);
    let settled = all();
    let off = bindings(
        graph.plan(OFF).unwrap(),
        epoch,
        4,
        [&base, &ray_inputs[2]],
        ts,
        1,
    );
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 4, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!(four(&d, &c, &base.texture), source);
    assert_eq!(all(), settled);
    assert_state();
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (6, 0));
    let p = params(cameras[2], 0.3, 0.4);
    let next_volume = p.constants([W, H]).unwrap();
    let bad_warm = resolve_wire(cameras[2], 0.3, Some((cameras[2], times[2])));
    assert_eq!(
        unsafe { controls.update(&c, epoch, 5, &next_volume, &bad_warm, cameras[2]) },
        Err(CloudControlError::HistoryMismatch)
    );
    let warm5 = bindings(
        graph.plan(WARM).unwrap(),
        epoch,
        5,
        [&base, &ray_inputs[2]],
        ts,
        0,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, epoch, 5, Some(&arena), &warm5) },
        Err(GraphError::StaleCloudTemporalControls(WARM))
    ));
    let resolve_cold = resolve_wire(cameras[2], 0.3, None);
    let mut empty = next_volume;
    empty[128..132].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        unsafe { controls.update(&c, epoch, 6, &empty, &resolve_cold, cameras[2]) },
        Err(CloudControlError::InvalidControls)
    );
    assert_eq!(all(), settled);
    assert_state();
    unsafe { controls.update(&c, epoch, 7, &next_volume, &resolve_cold, cameras[2]) }.unwrap();
    let cold7 = bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        7,
        [&base, &ray_inputs[2]],
        ts,
        1,
    );
    assert!(unsafe { graph.execute_frame(COLD, epoch, 7, Some(&arena), &cold7) }.is_ok());
    let o = observe(&d, &c, &arena, ts, 1);
    let counts = check(
        &o,
        p,
        CoverageScale::FULL,
        cameras[2],
        &ray_charts[2],
        &source,
        None,
    );
    assert_eq!(&counts[1..], &[0, 0, 0]);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 0));
    assert_state();

    // Real admitted partial failure: the first march writes, then the second
    // pass sees the actual externally bound high PS SRV alias of its final
    // output and refuses before mutation. The consumed upload and old paired
    // prior cannot subsequently authorize another frame or graph session.
    let next = params(cameras[2], 0.4, 0.4).constants([W, H]).unwrap();
    let warm = resolve_wire(cameras[2], 0.4, Some((cameras[2], 0.3)));
    unsafe { controls.update(&c, epoch, 8, &next, &warm, cameras[2]) }.unwrap();
    let settled = all();
    let NativeView::Texture { srv: alias, .. } = arena.view(ts[6]).unwrap().native else {
        panic!("actual resolve output")
    };
    unsafe {
        c.PSSetShaderResources(127, Some(&[Some(alias.clone())]));
    }
    let partial = bindings(
        graph.plan(WARM).unwrap(),
        epoch,
        8,
        [&base, &ray_inputs[2]],
        ts,
        0,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, epoch, 8, Some(&arena), &partial) },
        Err(GraphError::Guard(
            gge_gfx_d3d11::pass_state::PassError::Aliased
        ))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 0));
    assert_eq!(high(), Some(id(alias)));
    let after = all();
    for i in [1, 2, 3, 6, 7] {
        assert_eq!(after[i], settled[i]);
    }
    assert_ne!(
        after[4], settled[4],
        "actual fresh march changed before refused resolve"
    );
    unsafe {
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    assert_state();
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, epoch, 8, Some(&arena), &partial) },
        Err(GraphError::StaleCloudTemporalControls(WARM))
    ));
    let other = bindings(
        rival.plan(WARM).unwrap(),
        epoch,
        8,
        [&base, &ray_inputs[2]],
        ts,
        0,
    );
    assert!(matches!(
        unsafe { rival.execute_frame(WARM, epoch, 8, Some(&arena), &other) },
        Err(GraphError::StaleCloudTemporalControls(WARM))
    ));
    let next = params(cameras[2], 0.5, 0.4).constants([W, H]).unwrap();
    let warm = resolve_wire(cameras[2], 0.5, Some((cameras[2], 0.4)));
    assert_eq!(
        unsafe { controls.update(&c, epoch, 9, &next, &warm, cameras[2]) },
        Err(CloudControlError::HistoryMismatch)
    );
    assert_eq!(all(), after);
    assert_eq!(rival.issued_dispatches(), 0);
    assert_state();
}

// A second independent fixture checks the *same current* volume and fixed
// receiver projection before any selected graph pass. This does not compose
// two lighting results into a final game frame: each explicit qualified
// effect branch exports its own distinct scene-linear texture.
const SHADOW: &str = include_str!("../../../shaders/cloud/cloud_shadow_cs.hlsl");
const SHADOW_DIRECT: Shape = Shape {
    domain: Domain::CloudShadowDirect,
    ..HDR
};
const SHADOW_DEPTH: Shape = Shape {
    domain: Domain::CloudShadowDepth,
    format: Format::R32DepthFamily,
    ..HDR
};
const SHADOW_NORMAL: Shape = Shape {
    domain: Domain::CloudShadowNormal,
    ..HDR
};
const SHADOW_MASK: Shape = Shape {
    domain: Domain::CloudShadowReceiverMask,
    ..HDR
};
const SHADOW_OPTICAL: Shape = Shape {
    domain: Domain::CloudShadowOptical,
    ..HDR
};
const SHADOW_DIAG: Shape = Shape {
    domain: Domain::CloudShadowDiagnostic,
    ..HDR
};
const NEAR: f32 = 0.1;
const FAR: f32 = 64.;
const GROUND_Z: f32 = 12.;
const STRENGTH: f32 = 0.65;
fn combined_plan(which: PlanId) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let mut decl = DECL.to_vec();
    decl.extend([
        resource(10, SHADOW_DIRECT, Storage::Input { backing: 110 }),
        resource(11, SHADOW_DEPTH, Storage::Input { backing: 111 }),
        resource(12, SHADOW_NORMAL, Storage::Input { backing: 112 }),
        resource(13, SHADOW_MASK, Storage::Input { backing: 113 }),
        resource(14, HDR, Storage::Retained),
        resource(15, SHADOW_OPTICAL, Storage::Retained),
        resource(16, SHADOW_DIAG, Storage::Retained),
    ]);
    let mr = [port(0, HDR), port(1, RAYS)];
    let mw = [port(2, MARCH_COLOR), port(3, SCATTER), port(4, GEOMETRY)];
    let cold = [
        port(0, HDR),
        port(1, RAYS),
        port(3, SCATTER),
        port(4, GEOMETRY),
    ];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        cold[3],
        port(8, SCATTER),
        port(9, GEOMETRY),
    ];
    let rw = [port(5, HDR), port(6, SCATTER), port(7, DIAG)];
    let sr = [
        port(0, HDR),
        port(10, SHADOW_DIRECT),
        port(11, SHADOW_DEPTH),
        port(12, SHADOW_NORMAL),
        port(13, SHADOW_MASK),
    ];
    let sw = [
        port(14, HDR),
        port(15, SHADOW_OPTICAL),
        port(16, SHADOW_DIAG),
    ];
    let passes = [
        Pass {
            id: PassId(10),
            name: "shared current volume march",
            reads: &mr,
            writes: &mw,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "same-current cold optics",
            reads: &cold,
            writes: &rw,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(21),
            name: "same-current warm optics",
            reads: &warm,
            writes: &rw,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(30),
            name: "same-density independent direct shadow",
            reads: &sr,
            writes: &sw,
            after: &[],
            variants: active,
        },
    ];
    let (mode, exports): (_, &[_]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(5), ResourceId(14)])
    };
    let compiled = compile(&decl, &passes, exports, v(which.0)).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports,
            history: &HISTORY,
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn combined_bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 6],
    ts: [Ticket; 11],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    let old = 1 - current;
    plan.resources()
        .iter()
        .map(|p| {
            let loan = |index: usize| Source::Input {
                texture: &inputs[index].texture,
                srv: &inputs[index].srv,
                producer_epoch: epoch,
                producer_submission: submission,
            };
            let (declared_backing, source) = match p.resource.id.0 {
                x @ 0..=1 => (Some(100 + u64::from(x)), loan(x as usize)),
                2 => (None, Source::Arena { ticket: ts[4] }),
                3 => (None, Source::Arena { ticket: ts[5] }),
                4 => (
                    None,
                    Source::Arena {
                        ticket: ts[current],
                    },
                ),
                5 => (None, Source::Arena { ticket: ts[6] }),
                6 => (
                    None,
                    Source::Arena {
                        ticket: ts[2 + current],
                    },
                ),
                7 => (None, Source::Arena { ticket: ts[7] }),
                8 => (
                    Some(102),
                    Source::Arena {
                        ticket: ts[2 + old],
                    },
                ),
                9 => (Some(103), Source::Arena { ticket: ts[old] }),
                x @ 10..=13 => (Some(100 + u64::from(x)), loan(x as usize - 8)),
                x @ 14..=16 => (
                    None,
                    Source::Arena {
                        ticket: ts[8 + x as usize - 14],
                    },
                ),
                _ => panic!(),
            };
            NativeBinding {
                id: p.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn shadow_shader(d: &ID3D11Device) -> ID3D11ComputeShader {
    let source = SHADOW.replacen("#include \"cloud_volume_cs.hlsl\"", VOLUME, 1);
    let bytes = compile_native(&source, s!("CSCloudShadow"), s!("cs_5_0"));
    let (r, desc) = reflection(&bytes);
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (0x0005_0050, 2, 10)
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!((x, y, z), (8, 8, 1));
    let reads = [
        "OwnedOriginal",
        "OwnedSunDirect",
        "NativeDepth",
        "NativeNormal",
        "ReceiverMask",
    ];
    let writes = ["ShadowColor", "ShadowOptical", "ShadowDiagnostic"];
    let mut mask = [0u32; 3];
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        let n = unsafe { b.Name.to_string().unwrap() };
        let slot = b.BindPoint as usize;
        match b.Type {
            D3D_SIT_CBUFFER => {
                assert!(slot < 2);
                let expected = ["CloudReference", "ShadowReceiver"][slot];
                assert_eq!(n, expected);
                let cb = unsafe { r.GetConstantBufferByName(b.Name).unwrap() };
                let mut bd = D3D11_SHADER_BUFFER_DESC::default();
                unsafe {
                    cb.GetDesc(&mut bd).unwrap();
                }
                assert_eq!(bd.Size, [144, 32][slot]);
                mask[0] |= 1 << slot;
            }
            D3D_SIT_TEXTURE => {
                assert!((2..7).contains(&slot));
                assert_eq!(n, reads[slot - 2]);
                assert_eq!(
                    (b.Dimension, b.ReturnType),
                    (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
                );
                mask[1] |= 1 << (slot - 2);
            }
            D3D_SIT_UAV_RWTYPED => {
                assert!((2..5).contains(&slot));
                assert_eq!(n, writes[slot - 2]);
                assert_eq!(
                    (b.Dimension, b.ReturnType),
                    (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
                );
                mask[2] |= 1 << (slot - 2);
            }
            _ => panic!("unexpected sparse native binding"),
        }
    }
    assert_eq!(mask, [3, 31, 7]);
    let mut cs = None;
    unsafe {
        d.CreateComputeShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
            .unwrap();
    }
    cs.unwrap()
}
fn receiver_wire(camera: CloudCamera) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    for (dst, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([
        NEAR,
        FAR,
        camera.tan_half_fov[0],
        camera.tan_half_fov[1],
        STRENGTH,
        0.,
        0.,
        0.,
    ]) {
        *dst = value.to_le_bytes();
    }
    bytes
}
fn depth_plane(d: &ID3D11Device, values: &[f32]) -> Input {
    assert_eq!(values.len(), PIXELS);
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32_TYPELESS,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_DEPTH_STENCIL.0) as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: values.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )
        .unwrap();
    }
    let texture = texture.unwrap();
    let (mut srv, mut dsv) = (None, None);
    unsafe {
        d.CreateShaderResourceView(
            &texture,
            Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            }),
            Some(&mut srv),
        )
        .unwrap();
        d.CreateDepthStencilView(
            &texture,
            Some(&D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D32_FLOAT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                Flags: 0,
                Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
                },
            }),
            Some(&mut dsv),
        )
        .unwrap();
    }
    let dsv = dsv.unwrap();
    assert_eq!(id(&unsafe { dsv.GetResource().unwrap() }), id(&texture));
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn combined_params(camera: CloudCamera, time: f32) -> Parameters {
    let mut p = params(camera, time, 0.3);
    p.cloud.box_min = [-30., -1., 8.];
    p.cloud.box_max = [30., 10., 24.];
    p
}
fn metric_z(raw: f32) -> f32 {
    NEAR / (1. - raw * (1. - NEAR / FAR))
}
fn check_shadow(
    p: Parameters,
    coverage: CoverageScale,
    camera: CloudCamera,
    depth: &[f32],
    base: &Image,
    direct: &Image,
    outputs: [&Image; 3],
) -> usize {
    let [color, optical, diag] = outputs;
    let mut positives = 0;
    for i in 0..PIXELS {
        assert_eq!(color[i][3].to_bits(), base[i][3].to_bits());
        if depth[i] == 1. {
            assert_eq!(color[i], base[i]);
            assert_eq!(optical[i], [0., 0., 1., 0.]);
            assert_eq!(diag[i], [0.; 4]);
            continue;
        }
        let x = i % W as usize;
        let y = i / W as usize;
        let z = metric_z(depth[i]);
        // Independent, known fixed-axis perspective receiver. The actual D32
        // source and ray first-opaque distance were derived from the same z.
        let world = [
            camera.origin[0]
                + (2. * ((x as f32 + 0.5) / W as f32) - 1.) * camera.tan_half_fov[0] * z,
            camera.origin[1]
                + (1. - 2. * ((y as f32 + 0.5) / H as f32)) * camera.tan_half_fov[1] * z,
            camera.origin[2] + z,
        ];
        let mut receiver = p;
        receiver.cloud.origin = world;
        let ray = Ray {
            direction: p.cloud.sun_direction,
            opaque_distance: SKY,
        };
        let expected =
            weather::reference_with_coverage(receiver, coverage, ray, [0., 0., 0., 0.]).unwrap();
        let bounds = geometry_reference(receiver, coverage, ray);
        assert!(bounds[2] > bounds[1]);
        assert!(expected.transmittance < 0.999);
        near(optical[i][0], bounds[1], 3e-3, "shadow entry", i, 0);
        near(optical[i][1], bounds[2], 3e-3, "shadow exit", i, 1);
        near(
            optical[i][2],
            expected.transmittance,
            2e-3,
            "shadow optical T",
            i,
            2,
        );
        assert_eq!(optical[i][3], p.cloud.steps as f32);
        for (k, v) in direct[i][..3].iter().enumerate() {
            near(
                color[i][k],
                f64::from(base[i][k])
                    - f64::from(*v) * f64::from(STRENGTH) * (1. - expected.transmittance),
                2e-3,
                "direct-only shadow",
                i,
                k,
            );
        }
        assert_eq!(diag[i], [1., 1., 1., 0.]);
        assert_ne!(color[i], base[i]);
        positives += 1;
    }
    positives
}

#[test]
fn actual_shared_cloud_volume_and_receiver_projection_refuse_crossed_wires() {
    run_combined_cloud_profile(false, false);
}
#[test]
fn actual_profiled_combined_cloud_graph_current_native_pixels_and_markers() {
    run_combined_cloud_profile(true, false);
}
#[test]
fn actual_owned_cloud_quality_transition_cold_then_temporal_same_current_shadow() {
    run_combined_cloud_profile(true, true);
}
// A real validated v2 document, not a caller's fabricated raw GPU knob.
fn cloud_preset(coverage: f64) -> gge_presets::Preset {
    let v2 = gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Natural)
        .unwrap()
        .migrate_v2();
    let mut json: serde_json::Value = serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(true);
    json["effects"]["clouds"] = serde_json::json!({"enabled":true,"coverage":coverage});
    gge_presets::Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn covered_shadow_work(
    planner: &mut gge_shader_pack::cloud_shadow::Planner,
    volume: temporal::CoveredFrame,
    inputs: [&Input; 6],
) -> gge_shader_pack::cloud_shadow::Work {
    use gge_shader_pack::{ao, cloud_shadow as shadow};
    let frame = volume.frame;
    let stamp = ao::Stamp {
        generation: NonZeroU64::new(frame.generation).unwrap(),
        frame: NonZeroU64::new(frame.sequence).unwrap(),
        submission: NonZeroU64::new(frame.sequence).unwrap(),
    };
    let geometry = ao::Frame {
        stamp,
        extent: frame.extent,
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin: frame.camera.origin,
        clock_ns: (f64::from(frame.params.cloud.time_seconds) * 1e9) as u64,
        camera_cut: frame.cut,
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: frame.camera.tan_half_fov,
        },
        settings: ao::Settings {
            radius_m: 1.,
            angular_bias: 0.04,
            strength: 1.,
            quality: ao::Quality::Low,
        },
    };
    let proven = |i: usize, role, format| shadow::Proven {
        stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(id(&inputs[i].texture) as u64).unwrap(),
            format,
            extent: frame.extent,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    let shadow::Action::Apply(work) = planner
        .plan_covered(
            true,
            shadow::Frame {
                geometry,
                volume: frame,
                strength: STRENGTH,
            },
            volume,
            Some(shadow::Inputs {
                original: proven(0, shadow::Role::Original, ao::Format::Float4),
                direct: proven(2, shadow::Role::Direct, ao::Format::Float4),
                depth: proven(3, shadow::Role::Depth, ao::Format::DepthR32Float),
                normal: proven(4, shadow::Role::Normal, ao::Format::Float4),
                mask: proven(5, shadow::Role::Mask, ao::Format::Float4),
            }),
        )
        .unwrap()
    else {
        panic!("covered owner shadow must be active");
    };
    work
}
fn run_combined_cloud_profile(profiled: bool, quality_transition: bool) {
    let (d, c) = device();
    let mut camera = camera(0.);
    camera.origin[1] = -3.;
    let depth_values: Vec<_> = (0..PIXELS)
        .map(|i| {
            if (i / W as usize) < H as usize / 2 {
                1.
            } else {
                (1. - NEAR / GROUND_Z) / (1. - NEAR / FAR)
            }
        })
        .collect();
    let mut ray_values = rays(camera, false);
    for (i, ray) in ray_values.iter_mut().enumerate() {
        ray[3] = if depth_values[i] == 1. {
            SKY
        } else {
            metric_z(depth_values[i]) / ray[2]
        };
    }
    let source = base_image();
    let direct_values: Image = depth_values
        .iter()
        .map(|x| {
            if *x == 1. {
                [0.; 4]
            } else {
                [0.2, 0.18, 0.16, 0.]
            }
        })
        .collect();
    let normal_values: Image = depth_values
        .iter()
        .map(|x| if *x == 1. { [0.; 4] } else { [0., 1., 0., 1.] })
        .collect();
    let mask_values: Image = depth_values
        .iter()
        .map(|x| if *x == 1. { [0.; 4] } else { [1., 0., 1., 0.] })
        .collect();
    let base = input(&d, &source);
    let ray = input(&d, &ray_values);
    let direct = input(&d, &direct_values);
    let depth = depth_plane(&d, &depth_values);
    let normal = input(&d, &normal_values);
    let mask = input(&d, &mask_values);
    let inputs = [&base, &ray, &direct, &depth, &normal, &mask];
    let host = input(&d, &vec![[0.125, 0.25, 0.75, 1.]; PIXELS]);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 11]).unwrap() else {
        panic!()
    };
    let ts: [Ticket; 11] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 92,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let march = compute(
        &d,
        &MARCH.replacen("#include \"cloud_volume_cs.hlsl\"", VOLUME, 1),
        s!("CSCloudTemporalMarch"),
        &["Background", "RayDepth"],
        &["Composite", "ScatterT", "CloudGeometry"],
        Some(144),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSCloudTemporalResolve"),
        &[
            "Background",
            "RayDepth",
            "CurrentScatterT",
            "CurrentGeometry",
            "PreviousScatterT",
            "PreviousGeometry",
        ],
        &["Composite", "ResolvedScatterT", "Diagnostic"],
        Some(112),
    );
    let shadow = shadow_shader(&d);
    let cc = unsafe { CloudTemporalConstants::new(&c, epoch, [W, H]) }.unwrap();
    let sc = unsafe { CloudShadowConstants::new(&c, epoch, [W, H]) }.unwrap();
    let records = |plan_id, resolve_pass| {
        [
            PassRecipe::CloudTemporalMarch(CloudRecipe {
                plan: plan_id,
                pass: PassId(10),
                shader: &march,
                constants: &cc,
            }),
            PassRecipe::CloudTemporalResolve(CloudRecipe {
                plan: plan_id,
                pass: PassId(resolve_pass),
                shader: &resolve,
                constants: &cc,
            }),
            PassRecipe::CloudShadow(CloudShadowRecipe {
                plan: plan_id,
                pass: PassId(30),
                shader: &shadow,
                constants: &sc,
            }),
        ]
    };
    let mut recipes = Vec::new();
    recipes.extend(records(COLD, 20));
    recipes.extend(records(WARM, 21));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            epoch,
            vec![combined_plan(OFF), combined_plan(COLD), combined_plan(WARM)],
            &recipes,
        )
    }
    .unwrap();
    let mut profile = profiled.then(|| unsafe {
        native_profile_support::Witness::new(&graph, &[OFF, COLD, WARM], &[(8, 0), (8, 1), (8, 2)])
    });
    unsafe {
        c.CSSetShader(&shadow, None);
        c.CSSetShaderResources(
            0,
            Some(&std::array::from_fn::<_, 7, _>(|_| Some(host.srv.clone()))),
        );
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    let before = state(&c);
    let extra_state = || {
        let (mut cs, mut ps) = ([None], [None]);
        unsafe {
            c.CSGetShaderResources(6, Some(&mut cs));
            c.PSGetShaderResources(127, Some(&mut ps));
        }
        assert_eq!(cs[0].as_ref().map(id), Some(id(&host.srv)));
        assert_eq!(ps[0].as_ref().map(id), Some(id(&host.srv)));
    };
    for t in ts {
        let NativeView::Texture { uav: Some(uav), .. } = arena.view(t).unwrap().native else {
            panic!()
        };
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[17., 18., 19., 0.25]);
        }
    }
    let all = || ts.map(|t| four(&d, &c, texture(&arena, t)));
    let poison = all();
    let volume = combined_params(camera, 0.).constants([W, H]).unwrap();
    let recv = receiver_wire(camera);
    let mut rotated = camera;
    rotated.right = [0., 0., -1.];
    rotated.forward = [1., 0., 0.];
    for submission in 1..=3 {
        let (mut other, mut r, mut cam) = (volume, recv, camera);
        match submission {
            1 => other[12..16].copy_from_slice(&0.125f32.to_le_bytes()),
            2 => r[8..12].copy_from_slice(&0.45f32.to_le_bytes()),
            3 => cam = rotated,
            _ => unreachable!(),
        }
        // Independently valid actual uploads, intentionally crossed pair. The
        // combined preadmission must reject before touching either branch.
        unsafe {
            cc.update(
                &c,
                epoch,
                submission,
                &volume,
                &resolve_wire(cam, 0., None),
                cam,
            )
            .unwrap();
            sc.update(&c, epoch, submission, &other, &r).unwrap();
        }
        let b = combined_bindings(graph.plan(COLD).unwrap(), epoch, submission, inputs, ts, 0);
        if let Some(p) = profile.as_mut() {
            // Exact same submitted proofs remain valid for refusal a second time; no marker or consumption.
            for _ in 0..2 {
                unsafe {
                    p.refuse(
                        &mut graph,
                        COLD,
                        epoch,
                        submission,
                        Some(&arena),
                        &b,
                        GraphError::CombinedCloudMismatch(COLD, PassId(30)),
                    )
                }
            }
        } else {
            assert!(matches!(
                unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &b) },
                Err(GraphError::CombinedCloudMismatch(COLD, PassId(30)))
            ));
        }
        assert_eq!(all(), poison);
        assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
        assert_eq!(state(&c), before);
        extra_state();
    }
    let mut prior: Option<Previous> = None;
    let mut owner_prior: Option<temporal::CoveredFrame> = None;
    let mut shadow_planner = gge_shader_pack::cloud_shadow::Planner::default();
    let mut full_same_clock: Option<(Image, Image)> = None;
    let mut reference_volume = None;
    let mut successful = 0u64;
    use temporal::Quality as Q;
    let cases: &[(u64, PlanId, f32, usize, Q, bool)] = if quality_transition {
        &[
            (4, COLD, 0., 0, Q::Low, false),
            (5, WARM, 0.125, 1, Q::Low, false),
            (6, COLD, 0.25, 0, Q::Balanced, true),
            (7, COLD, 0.375, 0, Q::Balanced, false),
            (8, WARM, 0.5, 1, Q::Balanced, false),
            (9, COLD, 0.625, 0, Q::High, false),
            (10, WARM, 0.75, 1, Q::High, false),
            // Same actual camera/source/time/quality; only mapped coverage changes.
            (11, COLD, 0.75, 0, Q::High, false),
            (12, WARM, 0.875, 1, Q::High, false),
        ]
    } else {
        &[
            (4, COLD, 0., 0, Q::Balanced, false),
            (5, WARM, 0.1, 1, Q::Balanced, false),
        ]
    };
    for &(submission, which, time, current, quality, reject_warm) in cases {
        let mut p = combined_params(camera, time);
        p.cloud.steps = quality.steps();
        let base_wire = p.constants([W, H]).unwrap();
        let frame = temporal::Frame {
            generation: epoch.resource_generation,
            sequence: submission,
            extent: [W, H],
            camera: temporal::Camera {
                origin: camera.origin,
                right: camera.right,
                up: camera.up,
                forward: camera.forward,
                tan_half_fov: camera.tan_half_fov,
            },
            params: p,
            quality,
            cut: false,
        };
        let mapped = quality_transition && submission >= 11;
        let mut current_covered = temporal::CoveredFrame::full(frame);
        let mut shadow_work = None;
        let mut v = base_wire;
        let mut shadow_v = base_wire;
        let mut shadow_r = recv;
        let r = if mapped {
            let temporal::CoveredAction::Active(selected) =
                gge_test_harness::owned_cloud_intent::clouds(
                    &cloud_preset(0.45),
                    Some(frame),
                    owner_prior,
                )
                .unwrap()
            else {
                panic!("qualified mapped coverage")
            };
            assert_eq!(
                selected.history(),
                if which == WARM {
                    temporal::History::Reproject
                } else {
                    temporal::History::Weather
                }
            );
            current_covered = selected.current();
            v = selected.march_constants().unwrap();
            let mut independent = base_wire;
            let effective = p.weather.controls().unwrap()[0] * 0.45f32;
            independent[128..132].copy_from_slice(&effective.to_le_bytes());
            assert_eq!(v, independent, "only known weather coverage word changes");
            let work = covered_shadow_work(&mut shadow_planner, current_covered, inputs);
            (shadow_v, shadow_r) = work.constants().unwrap();
            assert_eq!(shadow_v, v, "same exact sealed view/ground-shadow volume");
            assert_eq!(shadow_r, recv);
            shadow_work = Some(work);
            selected.constants().unwrap()
        } else if quality_transition {
            if let Some(old) = reference_volume {
                let mut compare = v;
                compare[12..16].copy_from_slice(&0u32.to_le_bytes());
                compare[120..124].copy_from_slice(&0u32.to_le_bytes());
                assert_eq!(
                    compare, old,
                    "only time and explicit march step tier change"
                );
            } else {
                let mut compare = v;
                compare[12..16].copy_from_slice(&0u32.to_le_bytes());
                compare[120..124].copy_from_slice(&0u32.to_le_bytes());
                reference_volume = Some(compare);
            }
            assert_eq!(
                u32::from_le_bytes(v[120..124].try_into().unwrap()),
                quality.steps()
            );
            let temporal::Action::Active(resolve) =
                temporal::select(true, frame, owner_prior.map(|p| p.frame)).unwrap()
            else {
                panic!("qualified explicit lab quality")
            };
            assert_eq!(
                resolve.history,
                if which == WARM {
                    temporal::History::Reproject
                } else if reject_warm || submission == 9 {
                    temporal::History::Settings
                } else {
                    temporal::History::NoPrevious
                }
            );
            if reject_warm {
                let forged = temporal::Resolve {
                    current: frame,
                    previous: owner_prior.map(|p| p.frame),
                    history: temporal::History::Reproject,
                };
                assert!(forged.constants().is_err());
                let preserved = all();
                let previous = prior.as_ref().expect("actual prior accepted frame");
                let bad = resolve_wire(camera, time, Some((previous.camera, previous.time)));
                unsafe {
                    sc.update(&c, epoch, submission, &v, &recv).unwrap();
                }
                assert_eq!(
                    unsafe { cc.update(&c, epoch, submission, &v, &bad, camera) },
                    Err(CloudControlError::HistoryMismatch)
                );
                let b = combined_bindings(
                    graph.plan(WARM).unwrap(),
                    epoch,
                    submission,
                    inputs,
                    ts,
                    current,
                );
                unsafe {
                    profile.as_mut().expect("quality profile companion").refuse(
                        &mut graph,
                        WARM,
                        epoch,
                        submission,
                        Some(&arena),
                        &b,
                        GraphError::StaleCloudTemporalControls(WARM),
                    );
                }
                assert_eq!(all(), preserved);
                assert_eq!(
                    (graph.issued_dispatches(), graph.issued_draws()),
                    (successful * 3, 0)
                );
                assert_eq!(state(&c), before);
                extra_state();
                // This was an attempted invalid update, not an accepted frame.
                // Retire actual logical + native history and use a later cold stamp.
                graph.invalidate_history().unwrap();
                owner_prior = None;
                prior = None;
                continue;
            }
            let exact = resolve.constants().unwrap();
            assert_eq!(
                exact,
                resolve_wire(
                    camera,
                    time,
                    if which == WARM {
                        prior.as_ref().map(|p: &Previous| (p.camera, p.time))
                    } else {
                        None
                    }
                )
            );
            exact
        } else {
            resolve_wire(
                camera,
                time,
                prior.as_ref().map(|p: &Previous| (p.camera, p.time)),
            )
        };
        unsafe {
            cc.update(&c, epoch, submission, &v, &r, camera).unwrap();
            sc.update(&c, epoch, submission, &shadow_v, &shadow_r)
                .unwrap();
        }
        let b = combined_bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            inputs,
            ts,
            current,
        );
        let witnessed = unsafe {
            native_profile_support::execute(
                &mut graph,
                which,
                epoch,
                submission,
                Some(&arena),
                &b,
                &d,
                &c,
                profile.as_mut(),
            )
        };
        let receipt = witnessed.native();
        assert_eq!(receipt.logical().submission(), submission);
        assert!(!receipt.logical().bypass());
        assert_eq!(receipt.exports().len(), 2);
        let exports: Vec<_> = receipt.exports().map(|e| id(e.texture())).collect();
        assert_eq!(
            exports,
            [id(texture(&arena, ts[6])), id(texture(&arena, ts[8]))]
        );
        assert_ne!(exports[0], exports[1]);
        let o = observe(&d, &c, &arena, ts[..8].try_into().unwrap(), current);
        let counts = check(
            &o,
            p,
            current_covered.coverage,
            camera,
            &ray_values,
            &source,
            if which == WARM { prior.as_ref() } else { None },
        );
        assert!(counts[0] > 0);
        if which == WARM {
            assert!(counts[1] > 0 && counts[2] > 0);
        } else if quality_transition {
            assert_eq!((counts[1], counts[2]), (0, 0));
        }
        let s = |i| four(&d, &c, texture(&arena, ts[i]));
        let shadow_results = [s(8), s(9), s(10)];
        assert_eq!(
            check_shadow(
                p,
                current_covered.coverage,
                camera,
                &depth_values,
                &source,
                &direct_values,
                [&shadow_results[0], &shadow_results[1], &shadow_results[2]]
            ),
            depth_values.iter().filter(|x| **x != 1.).count()
        );
        if quality_transition && submission == 10 {
            full_same_clock = Some((o.fresh.clone(), shadow_results[0].clone()));
        }
        if mapped {
            let work = shadow_work.expect("same exact typed current shadow work");
            if submission == 11 {
                let (full_view, full_shadow) = full_same_clock.as_ref().unwrap();
                // Current fresh optics (not prior resolved color) and actual
                // direct-only ground result must change for the same scene.
                assert!(
                    o.fresh
                        .iter()
                        .zip(full_view)
                        .any(|(a, b)| a[3] - b[3] > 0.01)
                );
                assert!(
                    shadow_results[0]
                        .iter()
                        .zip(full_shadow)
                        .any(|(a, b)| a[0] - b[0] > 0.001)
                );
                let i = depth_values.iter().position(|&z| z != 1.).unwrap();
                let expected = gge_shader_pack::cloud_shadow::evaluate(
                    work,
                    [i as u32 % W, i as u32 / W],
                    gge_shader_pack::cloud_shadow::Pixel {
                        base: source[i],
                        direct: direct_values[i],
                        depth: depth_values[i],
                        normal: normal_values[i],
                        mask: mask_values[i],
                    },
                )
                .unwrap();
                assert!((expected.optical[2] - f64::from(shadow_results[1][i][2])).abs() < 0.002);
            }
            shadow_planner.commit(work).unwrap();
        }
        prior = Some(Previous {
            camera,
            time,
            scatter: o.resolved,
            geometry: o.geometry,
        });
        successful += 1;
        if quality_transition {
            owner_prior = Some(current_covered);
        }
        for (input, expected) in [
            (&base, &source),
            (&ray, &ray_values),
            (&direct, &direct_values),
            (&normal, &normal_values),
            (&mask, &mask_values),
        ] {
            assert_eq!(four(&d, &c, &input.texture), *expected);
        }
        assert_eq!(read_floats(&d, &c, &depth.texture, 1), depth_values);
        assert_eq!(state(&c), before);
        extra_state();
    }
    assert_eq!(successful, if quality_transition { 8 } else { 2 });
    assert_eq!(
        (graph.issued_dispatches(), graph.issued_draws()),
        (successful * 3, 0)
    );
    if quality_transition {
        let last = owner_prior.unwrap();
        assert!(matches!(
            temporal::select(false, last.frame, Some(last.frame)).unwrap(),
            temporal::Action::Original
        ));
        assert_eq!(
            gge_test_harness::owned_cloud_intent::clouds(&cloud_preset(0.), None, Some(last))
                .unwrap(),
            temporal::CoveredAction::Original
        );
        let mut retired = shadow_planner.committed().unwrap().frame();
        retired.volume.sequence = 13;
        retired.geometry.stamp.frame = NonZeroU64::new(13).unwrap();
        retired.geometry.stamp.submission = NonZeroU64::new(13).unwrap();
        let zero = temporal::CoveredFrame {
            frame: retired.volume,
            coverage: CoverageScale::new(0.).unwrap(),
        };
        assert_eq!(
            shadow_planner.plan_covered(true, retired, zero, None),
            Ok(gge_shader_pack::cloud_shadow::Action::Original)
        );
        assert!(shadow_planner.committed().is_none());
    }
    let off_submission = if quality_transition { 13 } else { 6 };
    let settled = all();
    let off = combined_bindings(
        graph.plan(OFF).unwrap(),
        epoch,
        off_submission,
        inputs,
        ts,
        0,
    );
    let witnessed = unsafe {
        native_profile_support::execute(
            &mut graph,
            OFF,
            epoch,
            off_submission,
            None,
            &off,
            &d,
            &c,
            profile.as_mut(),
        )
    };
    let r = witnessed.native();
    assert!(r.logical().bypass());
    assert_eq!(id(r.exports().next().unwrap().texture()), id(&base.texture));
    assert_eq!(all(), settled);
    assert_eq!(
        (graph.issued_dispatches(), graph.issued_draws()),
        (successful * 3, 0)
    );
    assert_eq!(state(&c), before);
    extra_state();
    if let Some(p) = profile.as_mut() {
        assert_eq!(p.pending(), 0);
        p.finish();
    }
}
