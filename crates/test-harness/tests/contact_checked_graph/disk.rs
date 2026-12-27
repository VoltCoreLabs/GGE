//! Reuse the existing mandatory real G06 chart, actual known direct component,
//! geometry and composite shader; check the new finite angular disk separately.
use super::*;
use gge_shader_pack::{
    Layout, contact,
    contact_disk::{self, LightDisk, Route},
    offline_manifest, verify_contact_disk_owned_bundle,
};
use std::io::Write;

const DISK_SIGNAL: Shape = Shape {
    domain: Domain::ContactDiskSignal,
    ..SIGNAL
};
const DISK_DIAG: Shape = Shape {
    domain: Domain::ContactDiskDiagnostic,
    ..SIGNAL
};
const DISK_PASS: PassId = PassId(20);
const SIGNAL_ID: ResourceId = ResourceId(17);
const DIAG_ID: ResourceId = ResourceId(18);
fn disk_plan(which: PlanId, cross_original: bool) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = DECL.to_vec();
    decl.extend([
        resource(SIGNAL_ID.0, DISK_SIGNAL, Storage::Retained),
        resource(DIAG_ID.0, DISK_DIAG, Storage::Retained),
    ]);
    if cross_original {
        decl.push(resource(19, HDR, Storage::Input { backing: 107 }));
    }
    let geo = [
        port(3, NORMAL),
        port(4, MOTION),
        port(5, MASK),
        port(2, DEPTH),
    ];
    let trace_r = [
        port(2, DEPTH),
        port(3, NORMAL),
        port(5, MASK),
        port(1, DIRECT),
        port(0, HDR),
    ];
    let trace_w = [port(SIGNAL_ID.0, DISK_SIGNAL), port(DIAG_ID.0, DISK_DIAG)];
    let compose_r = [
        port(if cross_original { 19 } else { 0 }, HDR),
        port(1, DIRECT),
        port(5, MASK),
        trace_w[0],
    ];
    let compose_w = [port(11, HDR)];
    let mut passes = Vec::new();
    if which != OFF {
        for (id, name, reads, writes) in [
            (
                PassId(10),
                "actual current disk receiver-caster geometry",
                &[][..],
                &geo[..],
            ),
            (
                DISK_PASS,
                "actual finite angular disk",
                &trace_r[..],
                &trace_w[..],
            ),
            (
                PassId(40),
                "same original direct only",
                &compose_r[..],
                &compose_w[..],
            ),
        ] {
            passes.push(Pass {
                id,
                name,
                reads,
                writes,
                after: &[],
                variants: Variants::only(v),
            });
        }
    }
    let exports = [if which == OFF {
        ResourceId(0)
    } else {
        ResourceId(11)
    }];
    let compiled = compile(&decl, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        if which == OFF {
            Mode::Bypass {
                original: ResourceId(0),
            }
        } else {
            Mode::Execute
        },
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &exports,
            history: &HISTORY,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt();
    v.map(|x| x / length)
}
fn directions(disk: LightDisk) -> [[f64; 3]; 4] {
    let l = LIGHT.map(f64::from);
    let t = disk.tangent.map(f64::from);
    let b = unit(cross(l, t));
    let radius = f64::from(disk.tangent_radius) / 2f64.sqrt();
    [t, t.map(|x| -x), b, b.map(|x| -x)]
        .map(|axis| unit(std::array::from_fn(|k| l[k] + axis[k] * radius)))
}
// Independent metric f64 reference over actual read-back D32/normal/mask.
// Fixed 16 coarse samples and at most one four-probe crossing refinement.
fn ray(
    i: usize,
    origin: [f64; 3],
    direction: [f64; 3],
    s: &Surface<'_>,
    counts: &mut [u32; 4],
) -> Option<(f64, f64)> {
    let get = |t| {
        let q = sample_direction(origin, direction, t, s)?;
        (s.depth[index(q.xy)] >= 0. && s.depth[index(q.xy)] < 1.).then_some(q)
    };
    let mut previous = get(0.)?;
    let max = f64::from(DIST);
    let thickness = f64::from(THICK);
    let mut did_refine = false;
    for step in 1..=16 {
        counts[0] += 1;
        let now = get(f64::from(step) * max / 16.)?;
        let mut hit = now;
        let zero = (previous.delta < 0.) != (now.delta < 0.);
        let band = previous.delta > thickness && now.delta >= 0. && now.delta <= thickness;
        if !did_refine
            && candidate(previous, i, s)
            && candidate(now, i, s)
            && same_caster(previous, now, s)
            && (zero || band)
        {
            did_refine = true;
            let threshold = if zero { 0. } else { thickness };
            let (mut a, mut b) = (previous, now);
            for _ in 0..4 {
                counts[1] += 1;
                let mid = get((a.t + b.t) * 0.5)?;
                if !candidate(mid, i, s) || !same_caster(previous, mid, s) {
                    return None;
                }
                if (mid.delta < threshold) == (a.delta < threshold) {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            hit = if zero {
                if a.delta >= 0. { a } else { b }
            } else if a.delta <= thickness {
                a
            } else {
                b
            };
        }
        if candidate(hit, i, s) && hit.t >= 0.08 && hit.delta >= 0. && hit.delta <= thickness {
            let opacity = f64::from(STRENGTH) * (1. - hit.t / max).clamp(0., 1.).powi(2);
            if 1. - opacity < 1. {
                return Some((opacity, hit.t));
            }
        }
        previous = now;
    }
    None
}
fn oracle_disk(i: usize, s: &Surface<'_>, rays: [[f64; 3]; 4]) -> ([f64; 4], [u32; 4]) {
    let mut counts = [0; 4];
    let mut sum = 0.;
    let mut minimum = f64::from(DIST);
    if s.mask[i][0] != 1. {
        return (NEUTRAL, counts);
    }
    let n = std::array::from_fn(|k| f64::from(s.normal[i][k]));
    let center = point(i, z64(s.depth[i]));
    if dot(n, center) >= -0.001 || dot(n, LIGHT.map(f64::from)) <= 0.01 {
        return (NEUTRAL, counts);
    }
    let origin = std::array::from_fn(|k| center[k] + 0.04 * n[k]);
    for direction in rays {
        if dot(n, direction) <= 0.01 {
            continue;
        }
        counts[3] += 1;
        if let Some((opacity, distance)) = ray(i, origin, direction, s, &mut counts) {
            counts[2] += 1;
            sum += opacity;
            minimum = minimum.min(distance);
        }
    }
    let visibility = 1. - sum / 4.;
    (
        if counts[2] > 0 && visibility < 1. {
            [visibility, minimum, 1., 0.]
        } else {
            NEUTRAL
        },
        counts,
    )
}

pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    inputs: [&Input; 2],
    original: &[PassRecipe<'_>],
) {
    let src = include_str!("../../../../shaders/contact/contact_disk_cs.hlsl");
    let include = "#include \"contact_common.hlsli\"";
    assert_eq!(src.matches(include).count(), 1);
    let bytes = compile_native(
        &src.replacen(include, COMMON, 1),
        s!("CSContactDisk"),
        s!("cs_5_0"),
    );
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::ContactDiskOwnedLab;
    std::fs::File::create_new(dir.path().join(layout.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let verified = verify_contact_disk_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*verified, bytes);
    let shader = compute_bytes(
        d,
        &verified,
        &[
            "DeviceDepth",
            "WorldNormal",
            "ReceiverCasterMask",
            "OwnedDirect",
            "LinearBase",
        ],
        &["DiskShadow", "DiskDiagnostic"],
        Some(80),
    );
    let depth = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let tex = |role| ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role,
    };
    let (color, storage) = (tex(TextureRole::Color), tex(TextureRole::Storage));
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    // Exact current geometry/optional presentation and a separate consumer.
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, color, color, color, storage, storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts: [Ticket; 8] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 93,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let mut frame = contact_frame(epoch, 1);
    let choice = LightDisk {
        tangent: [1., 0., 0.],
        tangent_radius: 0.125,
    };
    frame.settings.quality = contact::Quality::Low;
    let Route::Disk(wire) = contact_disk::plan(true, frame, choice).unwrap() else {
        panic!()
    };
    assert_eq!(&wire[..64], &frame.trace_constants().unwrap());
    let controls = unsafe { ContactDiskConstants::new(c, epoch, [W, H]) }.unwrap();
    let PassRecipe::ContactGeometry(geometry) = original[0] else {
        panic!()
    };
    let recipes = [
        original[0],
        PassRecipe::ContactDiskTrace(ContactDiskRecipe {
            plan: COLD,
            pass: DISK_PASS,
            shader: &shader,
            constants: &controls,
        }),
        original[3],
    ];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, vec![disk_plan(COLD, true)], &recipes) },
        Err(GraphError::InvalidRecipe(COLD, DISK_PASS))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            c,
            epoch,
            vec![disk_plan(OFF, false), disk_plan(COLD, false)],
            &recipes,
        )
    }
    .unwrap();
    assert!(matches!(
        unsafe { graph.create_profiler(&[OFF, COLD], 1) },
        Err(ProfileError::UnsupportedRecipe(COLD, DISK_PASS))
    ));
    let bindings = |plan: &CheckedExecutionPlan, submission: u64| {
        plan.resources()
            .iter()
            .map(|r| {
                let (declared_backing, source) = match r.resource.id.0 {
                    j @ 0..=1 => (
                        Some(100 + u64::from(j)),
                        Source::Input {
                            texture: &inputs[j as usize].texture,
                            srv: &inputs[j as usize].srv,
                            producer_epoch: epoch,
                            producer_submission: submission,
                        },
                    ),
                    j => (
                        None,
                        Source::Arena {
                            ticket: ts[match j {
                                2 => 0,
                                3 => 1,
                                4 => 2,
                                5 => 3,
                                17 => 4,
                                18 => 5,
                                11 => 6,
                                _ => panic!(),
                            }],
                        },
                    ),
                };
                NativeBinding {
                    id: r.resource.id,
                    declared_backing,
                    source,
                }
            })
            .collect::<Vec<_>>()
    };
    let pristine = [
        four(d, c, &inputs[0].texture),
        four(d, c, &inputs[1].texture),
    ];
    let before = state(c);
    // Initial absent proof, zero/invalid wire consume no graph work.
    let native = bindings(graph.plan(COLD).unwrap(), 1);
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &native) },
        Err(GraphError::InvalidContactDiskControls(COLD, DISK_PASS))
    ));
    assert!(matches!(
        unsafe { controls.update(c, epoch, 0, &wire) },
        Err(ContactDiskControlError::StaleSubmission)
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    let mut old: Option<Image> = None;
    let mut paired = None;
    let mut partial = 0;
    for (count, (submission, radius, variant)) in [(1, 0.125, 0), (3, 0.125, 1), (4, 0.0625, 1)]
        .into_iter()
        .enumerate()
    {
        let disk = LightDisk {
            tangent_radius: radius,
            ..choice
        };
        let native = bindings(graph.plan(COLD).unwrap(), submission);
        let mut frame = contact_frame(epoch, submission);
        frame.settings.quality = contact::Quality::Low;
        let Route::Disk(wire) = contact_disk::plan(true, frame, disk).unwrap() else {
            panic!()
        };
        if count == 1 {
            let previous = four(d, c, texture(&arena, ts[4]));
            let old_counts = (graph.issued_dispatches(), graph.issued_draws());
            let mut bad = wire;
            bad[48..52].copy_from_slice(&(W + 1).to_le_bytes());
            assert!(matches!(
                unsafe { controls.update(c, epoch, 2, &bad) },
                Err(ContactDiskControlError::InvalidControls)
            ));
            let failed = bindings(graph.plan(COLD).unwrap(), 2);
            assert!(matches!(
                unsafe { graph.execute_frame(COLD, epoch, 2, Some(&arena), &failed) },
                Err(GraphError::InvalidContactDiskControls(COLD, DISK_PASS))
            ));
            assert_eq!(four(d, c, texture(&arena, ts[4])), previous);
            assert_eq!(
                (graph.issued_dispatches(), graph.issued_draws()),
                old_counts
            );
        }
        update(
            c,
            geometry.pixel_constants[0].as_ref().unwrap(),
            &[W, H, variant, 0],
        );
        unsafe { controls.update(c, epoch, submission, &wire) }.unwrap();
        if count == 0 {
            let mut stale = native.clone();
            stale
                .iter_mut()
                .find(|r| r.id == ResourceId(0))
                .unwrap()
                .source = Source::Input {
                texture: &inputs[0].texture,
                srv: &inputs[0].srv,
                producer_epoch: epoch,
                producer_submission: 0,
            };
            assert!(matches!(
                unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &stale) },
                Err(GraphError::ForeignEpoch(ResourceId(0)))
            ));
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
            assert_eq!(state(c), before);
        }
        let r =
            unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &native) }.unwrap();
        let out = r.exports().next().unwrap();
        assert_eq!(r.exports().len(), 1);
        assert_eq!(r.logical().submission(), submission);
        assert_eq!(id(out.texture()), id(texture(&arena, ts[6])));
        assert_ne!(id(out.texture()), id(texture(&arena, ts[7])));
        unsafe {
            c.CopyResource(texture(&arena, ts[7]), out.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        let output = four(d, c, texture(&arena, ts[7]));
        assert_eq!(output, four(d, c, texture(&arena, ts[6])));
        let depths = read_floats(d, c, texture(&arena, ts[0]), 1);
        let normals = four(d, c, texture(&arena, ts[1]));
        let masks = four(d, c, texture(&arena, ts[3]));
        let visibility = four(d, c, texture(&arena, ts[4]));
        let diagnostics = four(d, c, texture(&arena, ts[5]));
        let s = Surface {
            depth: &depths,
            normal: &normals,
            mask: &masks,
        };
        let rays = directions(disk);
        let (mut found, mut lit) = (0, 0);
        for i in 0..PIXELS {
            let floor = floor_z(i);
            assert!((z64(depths[i]) - floor.unwrap_or(6.)).abs() < 3e-4);
            assert_eq!(
                normals[i],
                if floor.is_some() {
                    [0., 1., 0., 1.]
                } else {
                    [0., 0., -1., 1.]
                }
            );
            let caster =
                floor.is_none() && (variant == 0 || !(10..=22).contains(&(i % W as usize)));
            assert_eq!(
                masks[i],
                [
                    u8::from(floor.is_some()) as f32,
                    u8::from(caster) as f32,
                    1.,
                    0.
                ]
            );
            let (expected, diag) = oracle_disk(i, &s, rays);
            close(visibility[i], expected, 4e-5);
            assert_eq!(
                diagnostics[i],
                diag.map(|v| v as f32),
                "actual disk probe counts {i} frame {submission}"
            );
            if diag[2] > 0 && diag[2] < 4 {
                partial += 1;
            }
            if expected[2] == 0. {
                lit += 1;
                assert_eq!(
                    output[i].map(f32::to_bits),
                    pristine[0][i].map(f32::to_bits)
                );
            } else {
                found += 1;
            }
            let color = std::array::from_fn(|k| {
                if k == 3 {
                    f64::from(pristine[0][i][k])
                } else {
                    f64::from(pristine[0][i][k]) - f64::from(pristine[1][i][k]) * (1. - expected[0])
                }
            });
            close(output[i], color, 4e-5);
            assert_eq!(output[i][3].to_bits(), pristine[0][i][3].to_bits());
        }
        assert!(
            found > 0 && lit > 0,
            "actual disk blockers and unshadowed receivers"
        );
        if let Some(previous) = &old {
            assert_ne!(
                &visibility, previous,
                "explicit changed angular disk/caster, no stale result"
            );
            if count == 1 {
                assert!(
                    previous
                        .iter()
                        .zip(&visibility)
                        .any(|(old, new)| old[0] < 1. && new[0] == 1.),
                    "actual removed caster newly lit with no old disk feedback"
                );
            }
        }
        if count == 1 {
            paired = Some((
                depths.clone(),
                normals.clone(),
                masks.clone(),
                diagnostics.clone(),
            ));
        }
        if count == 2 {
            let (d, n, m, diag) = paired.as_ref().unwrap();
            assert_eq!((&depths, &normals, &masks), (d, n, m));
            assert!(
                diag.iter().zip(&diagnostics).any(|(a, b)| a[2] != b[2]),
                "actual equal geometry different explicit disk radius changes blocked ray coverage"
            );
        }
        old = Some(visibility);
        assert_eq!(
            [
                four(d, c, &inputs[0].texture),
                four(d, c, &inputs[1].texture)
            ],
            pristine
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            ((count as u64 + 1) * 2, count as u64 + 1)
        );
        assert_eq!(state(c), before);
    }
    assert!(
        partial > 0,
        "actual partial disk coverage, not directional-only"
    );
    let old_output = four(d, c, texture(&arena, ts[6]));
    let native = bindings(graph.plan(OFF).unwrap(), 5);
    let r = unsafe { graph.execute_frame(OFF, epoch, 5, None, &native) }.unwrap();
    assert!(r.logical().bypass());
    assert_eq!(
        id(r.exports().next().unwrap().texture()),
        id(&inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (6, 3));
    assert_eq!(four(d, c, texture(&arena, ts[4])), old.unwrap());
    assert_eq!(four(d, c, texture(&arena, ts[6])), old_output);
    assert_eq!(state(c), before);
}
