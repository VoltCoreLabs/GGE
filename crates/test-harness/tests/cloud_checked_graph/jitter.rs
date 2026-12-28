//! Same actual owned cloud reference, distinct verified jitter march and isolated history.
use super::*;
use gge_shader_pack::{Layout, offline_manifest, verify_cloud_jitter_owned_bundle};
use std::io::Write;
const JITTER: &str = include_str!("../../../../shaders/cloud/cloud_jitter_march_cs.hlsl");

fn shaders(d: &ID3D11Device) -> (ID3D11ComputeShader, ID3D11ComputeShader) {
    let a = compile_native(JITTER, s!("CSCloudJitterMarch"), s!("cs_5_0"));
    let b = compile_native(RESOLVE, s!("CSCloudTemporalResolve"), s!("cs_5_0"));
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::CloudJitterOwnedLab;
    let [march, resolve] = layout.specs() else {
        panic!("exact two programs")
    };
    for (spec, bytes) in [(march, &a), (resolve, &b)] {
        std::fs::File::create_new(dir.path().join(spec.file))
            .unwrap()
            .write_all(bytes)
            .unwrap();
    }
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = verify_cloud_jitter_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*checked.march, a.as_slice());
    assert_eq!(&*checked.resolve, b.as_slice());
    assert_eq!(&*checked.manifest, manifest.as_slice());
    let (r, _) = reflection(&checked.march);
    let cb = unsafe { r.GetConstantBufferByName(s!("CloudReference")) }.unwrap();
    let mut desc = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut desc).unwrap() };
    assert_eq!((desc.Size, desc.Variables), (160, 10));
    for n in 0..desc.Variables {
        let v = unsafe { cb.GetVariableByIndex(n) }.unwrap();
        let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe { v.GetDesc(&mut vd).unwrap() };
        assert_eq!((vd.StartOffset, vd.Size), (n * 16, 16));
        if n == 9 {
            assert_eq!(unsafe { vd.Name.to_string().unwrap() }, "JitterPhase");
        }
    }
    (
        compute_bytes(
            d,
            &checked.march,
            &["Background", "RayDepth"],
            &["Composite", "ScatterT", "CloudGeometry"],
            Some(160),
        ),
        compute_bytes(
            d,
            &checked.resolve,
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
        ),
    )
}
fn phase(seed: u32, i: usize, submission: u64) -> f64 {
    // Independent permutation table, scalar unsigned wrapping hash.
    let x = i as u32 % W;
    let y = i as u32 / W;
    let mut hash = seed ^ 0x4a697438 ^ x.wrapping_mul(0x9e3779b9) ^ y.wrapping_mul(0x85ebca6b);
    hash = (hash ^ (hash >> 16)).wrapping_mul(0x7feb352d);
    hash = (hash ^ (hash >> 15)).wrapping_mul(0x846ca68b);
    hash ^= hash >> 16;
    let order = [0u32, 4, 2, 6, 1, 5, 3, 7];
    (f64::from(order[(submission % 8) as usize] ^ (hash % 8)) + 0.5) / 8.
}
// Independent f64 integral of authored density over the clipped segment,
// using the explicit phase; old midpoint for foreground. The separate
// collapsed-stratum case is checked from actual represented GPU bounds.
fn reference(
    p: Parameters,
    ray: [f32; 4],
    phase: f64,
    source: [f32; 4],
) -> ([f64; 4], [f64; 4], [f64; 4]) {
    let s = p.cloud;
    let o = s.origin.map(f64::from);
    let d = [ray[0], ray[1], ray[2]].map(f64::from);
    let empty = (source.map(f64::from), [0., 0., 0., 1.], [0., 0., 0., -1.]);
    let (mut begin, mut end) = (0f64, f64::from(ray[3]));
    for k in 0..3 {
        let (a, b) = (f64::from(s.box_min[k]), f64::from(s.box_max[k]));
        if d[k] == 0. {
            if o[k] < a || o[k] > b {
                return empty;
            }
        } else {
            let x = (a - o[k]) / d[k];
            let y = (b - o[k]) / d[k];
            begin = begin.max(x.min(y));
            end = end.min(x.max(y));
        }
        if end <= begin {
            return empty;
        }
    }
    let step = (end - begin) / f64::from(s.steps);
    let [coverage, gain, feather, taper] = p.weather.controls().unwrap().map(f64::from);
    let mut tau = 0.;
    let mut moment = 0.;
    for i in 0..s.steps {
        let t = begin + (f64::from(i) + phase) * step;
        let v: [f64; 3] = std::array::from_fn(|k| o[k] + t * d[k]);
        let wind = [s.wind[0], 0., s.wind[1]].map(f64::from);
        let q = std::array::from_fn(|k| {
            (v[k] - f64::from(s.time_seconds) * wind[k]) * f64::from(s.noise_scale)
        });
        let broad = noise(s.seed, [q[0] * 0.25, 11., q[2] * 0.25]);
        let mask = smooth((broad - (1. - coverage)) / feather);
        let height = ((v[1] - f64::from(s.box_min[1]))
            / (f64::from(s.box_max[1]) - f64::from(s.box_min[1])))
        .clamp(0., 1.);
        let vertical = smooth(height / taper) * smooth((1. - height) / taper);
        let detail = 1. - f64::from(s.variation) * (1. - smooth((noise(s.seed, q) - 0.2) / 0.6));
        let optical = f64::from(s.extinction_per_meter) * gain * mask * vertical * detail * step;
        tau += optical;
        moment += t * optical;
    }
    let t = (-tau).exp();
    let a = if tau < 0.001 {
        tau * (1. - 0.5 * tau)
    } else {
        1. - t
    };
    let g = f64::from(s.anisotropy);
    let mu = d
        .into_iter()
        .zip(s.sun_direction)
        .map(|(x, y)| x * f64::from(y))
        .sum::<f64>()
        .clamp(-1., 1.);
    let denom = 1. + g * g - 2. * g * mu;
    let phase = (1. - g * g) / (4. * std::f64::consts::PI * denom.powf(1.5));
    let st = std::array::from_fn(|k| {
        if k == 3 {
            t
        } else {
            a * (f64::from(s.ambient[k]) + phase * f64::from(s.sun_radiance[k]))
        }
    });
    let color = std::array::from_fn(|k| {
        if k == 3 {
            f64::from(source[k])
        } else {
            t * f64::from(source[k]) + st[k]
        }
    });
    let centroid = if tau > 1e-5 {
        (moment / tau).clamp(begin, end)
    } else {
        0.
    };
    (color, st, [centroid, begin, end, f64::from(ray[3])])
}
fn pins<'a>(base: &'a Input, rays: &'a Input) -> CloudJitterNativeInputs<'a> {
    CloudJitterNativeInputs {
        source: &base.texture,
        source_srv: &base.srv,
        rays: &rays.texture,
        rays_srv: &rays.srv,
    }
}
#[inline(never)]
pub(super) fn run() {
    let (d, c) = device();
    let mut source = base_image();
    let cam = camera(0.);
    let mut chart = rays(cam, false);
    let center = (H / 2 * W + W / 2) as usize;
    let edge = (H / 2 * W + W - 1) as usize;
    let malformed = 3usize;
    let invalid_ray = 4usize;
    source[malformed][0] = f32::NAN;
    chart[invalid_ray][..3].fill(0.);
    let mut p = params(cam, 0., 0.3);
    // Actual sky ray nearly tangent to the chart's far X face at z=8.
    // The tiny positive interval cannot represent all 32 strict interiors.
    let crossing = 8. * chart[edge][0] / chart[edge][2];
    p.cloud.box_max[0] = f32::from_bits(crossing.to_bits() + 8);
    let base = input(&d, &source);
    let ray_tex = input(&d, &chart);
    let other = input(&d, &chart);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 8]).unwrap() else {
        panic!()
    };
    let ts = std::array::from_fn::<_, 8, _>(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 92,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let (march, resolve) = shaders(&d);
    let controls = unsafe { CloudTemporalConstants::new_jitter(&c, epoch, [W, H]) }.unwrap();
    let midpoint = unsafe { CloudTemporalConstants::new(&c, epoch, [W, H]) }.unwrap();
    let recipes = |holder| {
        [
            PassRecipe::CloudJitterMarch(CloudRecipe {
                plan: COLD,
                pass: PassId(10),
                shader: &march,
                constants: holder,
            }),
            PassRecipe::CloudJitterResolve(CloudRecipe {
                plan: COLD,
                pass: PassId(20),
                shader: &resolve,
                constants: holder,
            }),
            PassRecipe::CloudJitterMarch(CloudRecipe {
                plan: WARM,
                pass: PassId(10),
                shader: &march,
                constants: holder,
            }),
            PassRecipe::CloudJitterResolve(CloudRecipe {
                plan: WARM,
                pass: PassId(21),
                shader: &resolve,
                constants: holder,
            }),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes(&midpoint)) },
        Err(GraphError::InvalidRecipe(COLD, PassId(10)))
    ));
    let actual = recipes(&controls);
    let mut old_marker = actual;
    old_marker[0] = PassRecipe::CloudTemporalMarch(CloudRecipe {
        plan: COLD,
        pass: PassId(10),
        shader: &march,
        constants: &controls,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &old_marker) },
        Err(GraphError::InvalidRecipe(COLD, PassId(10)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &actual) }.unwrap();
    let camera = temporal::Camera {
        origin: cam.origin,
        right: cam.right,
        up: cam.up,
        forward: cam.forward,
        tan_half_fov: cam.tan_half_fov,
    };
    let mut history = None;
    let mut prior = None;
    let mut observed = std::collections::BTreeSet::new();
    let mut phases = std::collections::BTreeSet::new();
    let mut blended = 0usize;
    for submission in 1..=8u64 {
        let cut = submission == 5;
        let frame = temporal::CoveredFrame::full(temporal::Frame {
            generation: epoch.resource_generation,
            sequence: submission,
            extent: [W, H],
            camera,
            params: p,
            quality: temporal::Quality::Balanced,
            cut,
        });
        let temporal::CoveredAction::Active(work) =
            temporal::select_covered(true, frame, history).unwrap()
        else {
            panic!()
        };
        let warm = work.previous().is_some();
        if cut {
            assert_eq!(work.history(), temporal::History::Cut);
            graph.invalidate_history().unwrap();
            prior = None;
        }
        if submission == 2 {
            // A new immutable jitter holder has no authorized predecessor, even
            // when the supplied camera/volume/settings match perfectly.
            let empty = unsafe { CloudTemporalConstants::new_jitter(&c, epoch, [W, H]) }.unwrap();
            assert_eq!(
                unsafe { empty.update_jitter(&c, epoch, submission, work, pins(&base, &ray_tex)) },
                Err(CloudControlError::HistoryMismatch)
            );
        }
        unsafe { controls.update_jitter(&c, epoch, submission, work, pins(&base, &ray_tex)) }
            .unwrap();
        let plan_id = if warm { WARM } else { COLD };
        let current = ((submission - 1) % 2) as usize;
        if submission == 1 {
            let wrong = bindings(
                graph.plan(plan_id).unwrap(),
                epoch,
                submission,
                [&base, &other],
                ts,
                current,
            );
            assert!(matches!(
                unsafe { graph.execute_frame(plan_id, epoch, submission, Some(&arena), &wrong) },
                Err(GraphError::StaleCloudTemporalControls(COLD))
            ));
            assert_eq!(graph.issued_dispatches(), 0);
        }
        let rows = bindings(
            graph.plan(plan_id).unwrap(),
            epoch,
            submission,
            [&base, &ray_tex],
            ts,
            current,
        );
        {
            let receipt =
                unsafe { graph.execute_frame(plan_id, epoch, submission, Some(&arena), &rows) }
                    .unwrap();
            assert_eq!(receipt.logical().submission(), submission);
            assert_eq!(
                id(receipt.exports().next().unwrap().texture()),
                id(texture(&arena, ts[6]))
            );
        }
        let out = observe(&d, &c, &arena, ts, current);
        assert_eq!(graph.issued_dispatches(), 2 * submission);
        assert_eq!(out.geometry[edge][3], SKY);
        let [_, lo, hi, _] = out.geometry[edge];
        assert!(hi > lo && hi.to_bits() - lo.to_bits() < p.cloud.steps);
        let step = (hi - lo) / p.cloud.steps as f32;
        // Actual native positive clip with at least one collapsed or adjacent
        // represented stratum: strict phase interior cannot exist everywhere.
        assert!((0..p.cloud.steps).any(|n| {
            let a = lo + n as f32 * step;
            let b = (lo + (n + 1) as f32 * step).min(hi);
            b.to_bits() <= a.to_bits() + 1
        }));
        assert_eq!(out.geometry[edge][0], 0.);
        assert_eq!(out.diag[edge][3], if warm { 1. } else { 0. });
        let [mut cloud, mut accepted] = [0usize; 2];
        for i in 0..PIXELS {
            if i == malformed {
                assert_eq!(out.march[i], [0.; 4]);
                assert_eq!(out.fresh[i], [0., 0., 0., 1.]);
                assert_eq!(out.output[i], [0.; 4]);
                assert_eq!(out.geometry[i], [0., 0., 0., -1.]);
                assert_eq!(out.diag[i], [0., -1., -1., 1.]);
                continue;
            }
            if i == invalid_ray {
                assert_eq!(out.march[i].map(f32::to_bits), source[i].map(f32::to_bits));
                assert_eq!(out.output[i].map(f32::to_bits), source[i].map(f32::to_bits));
                assert_eq!(out.geometry[i], [0., 0., 0., -1.]);
                assert_eq!(out.diag[i], [0., -1., -1., if warm { 1. } else { 0. }]);
                continue;
            }
            let ph = if chart[i][3] == SKY {
                phase(p.cloud.seed, i, submission)
            } else {
                0.5
            };
            let (color, st, geom) = reference(p, chart[i], ph, source[i]);
            for k in 0..4 {
                near(out.march[i][k], color[k], 2e-3, "jitter march color", i, k);
                near(out.fresh[i][k], st[k], 2e-3, "jitter fresh optics", i, k);
                near(out.geometry[i][k], geom[k], 3e-3, "jitter geometry", i, k);
            }
            assert_eq!(out.march[i][3].to_bits(), source[i][3].to_bits());
            assert_eq!(out.output[i][3].to_bits(), source[i][3].to_bits());
            if st[3] < 0.999 {
                cloud += 1;
            }
            if chart[i][3] == 5. {
                assert_eq!(out.march[i].map(f32::to_bits), source[i].map(f32::to_bits));
                assert_eq!(out.output[i].map(f32::to_bits), source[i].map(f32::to_bits));
            }
            let (resolved, diag) = temporal_reference(
                i,
                cam,
                p.cloud.time_seconds,
                &chart,
                &out.fresh,
                &out.geometry,
                prior.as_ref(),
            );
            assert_eq!(out.diag[i], diag, "jitter history pixel {i}");
            if diag[3] == 4. {
                accepted += 1;
                if (0..4).any(|k| (resolved[k] - f64::from(out.fresh[i][k])).abs() > 1e-5) {
                    blended += 1;
                }
            }
            if chart[i][3] != SKY {
                assert_eq!(
                    out.resolved[i].map(f32::to_bits),
                    out.fresh[i].map(f32::to_bits)
                );
            }
            for k in 0..4 {
                near(
                    out.resolved[i][k],
                    resolved[k],
                    2e-5,
                    "jitter resolve optics",
                    i,
                    k,
                );
            }
            for k in 0..3 {
                near(
                    out.output[i][k],
                    resolved[3] * f64::from(source[i][k]) + resolved[k],
                    2e-5,
                    "jitter resolved composition",
                    i,
                    k,
                );
            }
        }
        assert!(cloud > PIXELS / 2);
        if warm {
            assert!(accepted > 0);
        } else {
            assert_eq!(accepted, 0);
        }
        phases.insert((phase(p.cloud.seed, center, submission) * 16.) as u32);
        observed.insert(out.fresh[center][3].to_bits());
        history = Some(frame);
        prior = Some(Previous {
            camera: cam,
            time: p.cloud.time_seconds,
            scatter: out.resolved,
            geometry: out.geometry,
        });
    }
    assert_eq!(phases.len(), 8);
    assert!(observed.len() > 1 && blended > 0);
    let off = bindings(graph.plan(OFF).unwrap(), epoch, 9, [&base, &ray_tex], ts, 0);
    {
        let receipt = unsafe { graph.execute_frame(OFF, epoch, 9, Some(&arena), &off) }.unwrap();
        assert!(receipt.logical().bypass());
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(&base.texture)
        );
    }
    assert_eq!(graph.issued_dispatches(), 16);
    assert!(matches!(
        temporal::select_covered(false, history.unwrap(), history),
        Ok(temporal::CoveredAction::Original)
    ));
    println!(
        "GGE_WARP_CLOUD_JITTER phases={} distinct_center_transmission={} actual_reused_blends={blended} dispatches=16 off=0",
        phases.len(),
        observed.len()
    );
}
