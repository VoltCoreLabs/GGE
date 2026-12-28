//! Actual explicit owned G04 hemisphere ambient within the existing named fixture.
use super::*;
use gge_shader_pack::{ao, hemisphere_ambient as hemi};
const ACTIVE: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const UPPER: [f32; 3] = [1., 0.5, 0.25];
const LOWER: [f32; 3] = [0.25, 0.5, 1.];
const UNIFORM: [f32; 3] = [0.5, 0.75, 0.25];
const STRENGTH: f32 = 0.75;
const CANCEL: usize = ((H - 1) * W + W / 2) as usize;
const RAW: usize = CANCEL + 1;
const TILT: usize = ((H / 2) * W + 1) as usize;
const SHAPES: [Shape; 9] = [
    HDR,
    Shape {
        format: Format::R32DepthFamily,
        domain: Domain::HemisphereAmbientDepth,
        ..HDR
    },
    Shape {
        domain: Domain::HemisphereAmbientNormal,
        ..HDR
    },
    Shape {
        domain: Domain::HemisphereAmbientAlbedo,
        ..HDR
    },
    Shape {
        domain: Domain::HemisphereAmbientPrior,
        ..HDR
    },
    Shape {
        domain: Domain::HemisphereAmbientVisibility,
        ..HDR
    },
    HDR,
    Shape {
        domain: Domain::HemisphereAmbientTarget,
        ..HDR
    },
    Shape {
        domain: Domain::HemisphereAmbientDiagnostic,
        ..HDR
    },
];
fn route(which: PlanId) -> CheckedExecutionPlan {
    let decl: [Resource; 9] = std::array::from_fn(|i| {
        resource(
            i as u16,
            SHAPES[i],
            if i < 6 {
                Storage::Input {
                    backing: 200 + i as u64,
                }
            } else {
                Storage::Retained
            },
        )
    });
    let ports: [Port; 9] = std::array::from_fn(|i| port(i as u16, SHAPES[i]));
    let on = Variant::new(1).unwrap();
    let v = Variant::new(which.0).unwrap();
    let pass = [Pass {
        id: PASS,
        name: "explicit owned analytical hemisphere ambient replacement",
        reads: &ports[..6],
        writes: &ports[6..],
        after: &[],
        variants: Variants::only(on),
    }];
    let (exports, mode) = if which == OFF {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    } else {
        ([ResourceId(6)], Mode::Execute)
    };
    let compiled = compile(&decl, &pass, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &pass,
            exports: &exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn depth_input(d: &ID3D11Device, values: &[f32], capable: bool) -> Input {
    assert_eq!(values.len(), PIXELS);
    let bind = D3D11_BIND_SHADER_RESOURCE.0 as u32
        | if capable {
            D3D11_BIND_DEPTH_STENCIL.0 as u32
        } else {
            0
        };
    let mut t = None;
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
                BindFlags: bind,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: values.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut t),
        )
        .unwrap();
    }
    let texture = t.unwrap();
    let mut srv = None;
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
    }
    if capable {
        let mut dsv = None;
        unsafe {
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
        let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
        unsafe {
            dsv.GetDesc(&mut desc);
            assert_eq!(id(&dsv.GetResource().unwrap()), id(&texture));
        }
        assert_eq!(
            (desc.Format, desc.ViewDimension, desc.Flags),
            (DXGI_FORMAT_D32_FLOAT, D3D11_DSV_DIMENSION_TEXTURE2D, 0)
        );
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
struct Sources {
    base: Image,
    depth: Vec<f32>,
    normal: Image,
    albedo: Image,
    prior: Image,
    visibility: Image,
    valid: Vec<bool>,
    invalid_base: usize,
    occluded: usize,
}
fn authored() -> Sources {
    let mut base = Vec::new();
    let mut depth = Vec::new();
    let mut normal = Vec::new();
    let mut albedo = Vec::new();
    let mut prior = Vec::new();
    let mut visibility = Vec::new();
    let mut valid = Vec::new();
    // The existing authored floor/wall/aperture chart plus an explicit upper
    // ceiling patch with downward-facing native normals. Current visibility
    // is a known authored irradiance availability, not computed from D32.
    for i in 0..PIXELS {
        let x = i % W as usize;
        let y = i / W as usize;
        let (kind, z) = geometry(i);
        let ceiling = y < 3 && (4..=W as usize - 5).contains(&x);
        let receiver = ceiling || kind != Kind::Aperture;
        let n = if ceiling {
            [0., -1., 0., 1.]
        } else if kind == Kind::Floor {
            [0., 1., 0., 1.]
        } else if kind == Kind::Wall {
            [0., 0., -1., 1.]
        } else {
            [0.; 4]
        };
        let z = if ceiling { 4. } else { z as f32 };
        let d = if receiver {
            (1. - NEAR / z) / (1. - NEAR / FAR)
        } else {
            1.
        };
        let component = if receiver {
            [0.125, 0.125, 0.125, 0.]
        } else {
            [0.; 4]
        };
        // Pair authored by the same scene producer, not reconstructed from
        // arbitrary observed RGB. Nonambient residual is independently known.
        let residual = [
            0.375 + x as f32 / 128.,
            0.25 + y as f32 / 128.,
            0.5,
            0.25 + (i % 11) as f32 * 0.05,
        ];
        base.push([
            residual[0] + component[0],
            residual[1] + component[1],
            residual[2] + component[2],
            residual[3],
        ]);
        prior.push(component);
        depth.push(d);
        normal.push(n);
        albedo.push([0.5, 0.75, 0.25, 1.]);
        visibility.push([
            if (x + y).is_multiple_of(3) {
                0.25
            } else {
                0.75
            },
            0.5,
            0.,
            1.,
        ]);
        valid.push(receiver);
    }
    assert!(valid[TILT]);
    normal[TILT] = [0., 0.6, -0.8, 1.];
    // Binary-exact known upper ambient equals the old authored component.
    albedo[CANCEL] = [0.5, 0.5, 0.5, 1.];
    visibility[CANCEL] = [0.5, 0.5, 0., 1.];
    prior[CANCEL] = [0.25, 0.125, 0.0625, 0.];
    base[CANCEL] = [0.75, 0.5, 0.5625, base[CANCEL][3]];
    // Actual valid receiver's inactive channels preserve raw signed zero and
    // a positive subnormal original through both distinct illumination inputs.
    albedo[RAW][0] = 0.;
    albedo[RAW][1] = 0.;
    prior[RAW][0] = 0.;
    prior[RAW][1] = 0.;
    base[RAW][0] = -0.;
    base[RAW][1] = f32::from_bits(1);
    let bottom = (H as usize - 1) * W as usize;
    visibility[bottom][0] = -f32::from_bits(1);
    valid[bottom] = false;
    prior[bottom + 1][0] = base[bottom + 1][0] + 0.25;
    valid[bottom + 1] = false;
    normal[bottom + 2][3] = 0.;
    valid[bottom + 2] = false;
    albedo[bottom + 3][0] = 1.25;
    valid[bottom + 3] = false;
    visibility[bottom + 4][3] = 0.;
    valid[bottom + 4] = false;
    let invalid_base = bottom + 5;
    base[invalid_base][0] = -f32::from_bits(1);
    valid[invalid_base] = false;
    let occluded = bottom + 6;
    visibility[occluded] = [0., 0., -0., 1.];
    Sources {
        base,
        depth,
        normal,
        albedo,
        prior,
        visibility,
        valid,
        invalid_base,
        occluded,
    }
}
fn raw(a: &[[f32; 4]], b: &[[f32; 4]]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
    }
}
fn frame(ep: GraphEpoch, submission: u64, equal: bool) -> hemi::Frame {
    let n = NonZeroU64::new(submission).unwrap();
    hemi::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::new(ep.resource_generation).unwrap(),
            frame: n,
            submission: n,
        },
        extent: [W, H],
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: TAN,
        },
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        upper: if equal { UNIFORM } else { UPPER },
        lower: if equal { UNIFORM } else { LOWER },
        strength: STRENGTH,
    }
}
fn proof(frame: hemi::Frame, inputs: [&Input; 6]) -> hemi::Inputs {
    let proven = |i: usize, role, format| hemi::Proven {
        stamp: frame.stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(id(&inputs[i].texture) as u64).unwrap(),
            format,
            extent: [W, H],
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    use ao::Format::{DepthR32Float as D, Float4 as F};
    use hemi::Role as R;
    hemi::Inputs {
        pair: hemi::KnownAmbientPair {
            original: proven(0, R::OriginalWithKnownAmbient, F),
            component: proven(4, R::KnownPriorAmbientComponent, F),
        },
        depth: proven(1, R::NativeDepth, D),
        normal: proven(2, R::WorldNormal, F),
        albedo: proven(3, R::KnownAlbedo, F),
        visibility: proven(5, R::OwnedHemisphereVisibility, F),
    }
}
fn pins(inputs: [&Input; 6]) -> [HemisphereAmbientNativeInput<'_>; 6] {
    inputs.map(|v| HemisphereAmbientNativeInput {
        texture: &v.texture,
        srv: &v.srv,
    })
}
fn rows(
    inputs: [&Input; 6],
    epoch: GraphEpoch,
    submission: u64,
    ts: [Ticket; 3],
) -> Vec<NativeBinding<'_>> {
    route(ACTIVE)
        .resources()
        .iter()
        .map(|r| {
            let i = usize::from(r.resource.id.0);
            if i < 6 {
                NativeBinding {
                    id: r.resource.id,
                    declared_backing: Some(200 + i as u64),
                    source: Source::Input {
                        texture: &inputs[i].texture,
                        srv: &inputs[i].srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                }
            } else {
                NativeBinding {
                    id: r.resource.id,
                    declared_backing: None,
                    source: Source::Arena { ticket: ts[i - 6] },
                }
            }
        })
        .collect()
}
fn verify(s: &Sources, visibility: &Image, actual: &[Image; 3], equal: bool) -> [usize; 4] {
    let mut stats = [0; 4]; // up, side, down, active changed
    for (i, &valid) in s.valid.iter().enumerate() {
        if !valid {
            let expected = if i == s.invalid_base {
                [0.; 4]
            } else {
                s.base[i]
            };
            assert_eq!(actual[0][i].map(f32::to_bits), expected.map(f32::to_bits));
            assert_eq!(actual[1][i], [0.; 4]);
            assert_eq!(actual[2][i], [0.; 4]);
            continue;
        }
        let up = (1. + f64::from(s.normal[i][1])) * 0.5;
        let access = visibility[i].map(f64::from);
        let mut wanted = [0.; 4];
        let mut color = s.base[i].map(f64::from);
        for (k, value) in wanted[..3].iter_mut().enumerate() {
            // Independent f64 projected cosine integral of the two uniform
            // radiance hemispheres; explicit normal-specific availability.
            let sky = f64::from(if equal { UNIFORM[k] } else { UPPER[k] });
            let lower = f64::from(if equal { UNIFORM[k] } else { LOWER[k] });
            *value =
                f64::from(s.albedo[i][k]) * (up * access[0] * sky + (1. - up) * access[1] * lower);
            color[k] = (color[k] + f64::from(STRENGTH) * (*value - f64::from(s.prior[i][k])))
                .clamp(0., 64.);
            if equal {
                assert!((*value - f64::from(s.albedo[i][k]) * f64::from(UNIFORM[k])).abs() < 1e-12);
            }
        }
        close(actual[1][i], wanted, 0.00005);
        close(actual[0][i], color, 0.00005);
        close(actual[2][i], [up, access[0], access[1], 1.], 0.00005);
        assert_eq!(actual[0][i][3].to_bits(), s.base[i][3].to_bits());
        stats[if up == 1. {
            0
        } else if up == 0. {
            2
        } else {
            1
        }] += 1;
        stats[3] += usize::from((0..3).any(|k| (actual[0][i][k] - s.base[i][k]).abs() > 0.001));
    }
    assert!((actual[2][TILT][0] - 0.8).abs() < 0.00005);
    assert_eq!(actual[0][RAW][0].to_bits(), s.base[RAW][0].to_bits());
    assert_eq!(actual[0][RAW][1].to_bits(), s.base[RAW][1].to_bits());
    if !equal {
        assert_eq!(
            actual[0][CANCEL].map(f32::to_bits),
            s.base[CANCEL].map(f32::to_bits)
        );
        assert_eq!(actual[1][s.occluded], [0.; 4]);
        assert_eq!(actual[2][s.occluded][3], 1.);
        assert!(actual[0][s.occluded][0] < s.base[s.occluded][0]);
    }
    stats
}
#[inline(never)]
pub(super) fn run() {
    let (d, c) = device();
    let s = authored();
    let base = input(&d, &s.base);
    let depth = depth_input(&d, &s.depth, true);
    let normal = input(&d, &s.normal);
    let albedo = input(&d, &s.albedo);
    let prior = input(&d, &s.prior);
    let visibility = input(&d, &s.visibility);
    let first = [&base, &depth, &normal, &albedo, &prior, &visibility];
    for (native, pixels) in [
        (&base, &s.base),
        (&normal, &s.normal),
        (&albedo, &s.albedo),
        (&prior, &s.prior),
        (&visibility, &s.visibility),
    ] {
        raw(&four(&d, &c, &native.texture), pixels);
    }
    assert_eq!(
        read_floats(&d, &c, &depth.texture, 1)
            .into_iter()
            .map(f32::to_bits)
            .collect::<Vec<_>>(),
        s.depth.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    let equal_values = s
        .visibility
        .iter()
        .zip(&s.valid)
        .map(|(&v, &valid)| if valid { [1., 1., 0., 1.] } else { v })
        .collect::<Image>();
    let equal_visibility = input(&d, &equal_values);
    raw(&four(&d, &c, &equal_visibility.texture), &equal_values);
    let second = [&base, &depth, &normal, &albedo, &prior, &equal_visibility];
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let desc = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[desc; 3]).unwrap() else {
        panic!("actual hemisphere ambient arena");
    };
    let ts: [Ticket; 3] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let ep = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let shader = compute_with_common(
        &d,
        include_str!("../../../../shaders/gi/hemisphere_ambient_cs.hlsl"),
        ("#include \"diffuse_common.hlsli\"", COMMON),
        s!("CSHemisphereAmbient"),
        &[
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "OwnedAlbedo",
            "OwnedPriorAmbient",
            "OwnedHemisphereVisibility",
        ],
        &["Composite", "TargetAmbient", "Diagnostic"],
        Some(80),
    );
    let holder = unsafe { HemisphereAmbientConstants::new(&c, ep, [W, H]).unwrap() };
    let recipes = [PassRecipe::HemisphereAmbient(HemisphereAmbientRecipe {
        plan: ACTIVE,
        pass: PASS,
        shader: &shader,
        constants: &holder,
    })];
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![route(OFF), route(ACTIVE)], &recipes).unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[OFF, ACTIVE], 1) }.is_err());
    let f = frame(ep, 1, false);
    let mut zero = f;
    zero.strength = -0.;
    let mut bypass = hemi::Planner::default();
    assert_eq!(bypass.plan(true, zero, None), Ok(hemi::Action::Original));
    let mut alias_proof = proof(f, first);
    alias_proof.pair.component.view.resource = alias_proof.pair.original.view.resource;
    let mut refused = hemi::Planner::default();
    assert_eq!(
        refused.plan(true, f, Some(alias_proof)),
        Err(hemi::Error::Aliased)
    );
    // Current canonical proof of an actual SRV-only typeless texture cannot
    // substitute for a D32-capable owned native source.
    let bad_depth = depth_input(&d, &s.depth, false);
    let bad_inputs = [&base, &bad_depth, &normal, &albedo, &prior, &visibility];
    let mut bad = hemi::Planner::default();
    let hemi::Action::Apply(bad_work) = bad.plan(true, f, Some(proof(f, bad_inputs))).unwrap()
    else {
        panic!("typed proof should reach native backing guard");
    };
    let bad_holder = unsafe { HemisphereAmbientConstants::new(&c, ep, [W, H]).unwrap() };
    assert_eq!(
        unsafe { bad_holder.update(&c, ep, 1, bad_work, pins(bad_inputs)) },
        Err(HemisphereAmbientControlError::InvalidInputs)
    );
    let mut planner = hemi::Planner::default();
    let mut totals = [0; 4];
    for (submission, inputs, vis, equal) in [
        (1, first, &s.visibility, false),
        (2, second, &equal_values, true),
    ] {
        let f = frame(ep, submission, equal);
        let hemi::Action::Apply(work) = planner.plan(true, f, Some(proof(f, inputs))).unwrap()
        else {
            panic!("actual current hemisphere work");
        };
        let native = rows(inputs, ep, submission, ts);
        if submission == 1 {
            assert!(matches!(
                unsafe { graph.execute_frame(ACTIVE, ep, submission, Some(&arena), &native) },
                Err(GraphError::InvalidHemisphereAmbientControls(ACTIVE, PASS))
            ));
        }
        unsafe {
            holder
                .update(&c, ep, submission, work, pins(inputs))
                .unwrap()
        };
        if submission == 1 {
            for alias in [true, false] {
                let mut wrong = native.clone();
                let source = if alias {
                    wrong.iter().find(|r| r.id == ResourceId(0)).unwrap().source
                } else {
                    Source::Input {
                        texture: &prior.texture,
                        srv: &prior.srv,
                        producer_epoch: ep,
                        producer_submission: 0,
                    }
                };
                wrong
                    .iter_mut()
                    .find(|r| r.id == ResourceId(4))
                    .unwrap()
                    .source = source;
                assert!(matches!(
                    unsafe { graph.execute_frame(ACTIVE, ep, submission, Some(&arena), &wrong) },
                    Err(GraphError::InvalidHemisphereAmbientControls(ACTIVE, PASS))
                ));
            }
            assert_eq!(graph.issued_dispatches(), 0);
        }
        {
            let receipt = unsafe {
                graph
                    .execute_frame(ACTIVE, ep, submission, Some(&arena), &native)
                    .unwrap()
            };
            assert_eq!(
                id(receipt.exports().next().unwrap().texture()),
                id(texture(&arena, ts[0]))
            );
        }
        let actual = ts.map(|t| four(&d, &c, texture(&arena, t)));
        let counts = verify(&s, vis, &actual, equal);
        assert!(counts.into_iter().all(|n| n > 0));
        for (total, count) in totals.iter_mut().zip(counts) {
            *total += count;
        }
        planner.commit(work).unwrap();
    }
    assert_eq!(
        planner.plan(false, frame(ep, 3, false), None),
        Ok(hemi::Action::Original)
    );
    let off = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(200),
        source: Source::Input {
            texture: &base.texture,
            srv: &base.srv,
            producer_epoch: ep,
            producer_submission: 3,
        },
    }];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 3, None, &off).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert!(planner.committed().is_none());
    use std::io::Write;
    writeln!(std::io::stdout().lock(),"PASS owned analytical G04 hemisphere WARP up={} side={} down={} changed={} equal_hemisphere_native=true exact_cancel_raw=true off_dispatches=0 active_dispatches=2 physical_GPU_timing=not_measured GTA=unverified",totals[0],totals[1],totals[2],totals[3]).unwrap();
}
