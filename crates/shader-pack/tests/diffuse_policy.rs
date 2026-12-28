#[path = "gi_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact independent world-plane fixture; not every AO helper is diffuse-specific"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, Refusal, View},
    diffuse::{self, Action, Frame, Inputs, Layers, Proven, Quality, Role, Settings, Surface},
    ssr::{History, MotionSchedule},
};
use std::num::NonZeroU64;
fn frame(seq: u64, camera: [f32; 3], quality: Quality) -> Frame {
    Frame {
        geometry: scene::frame(
            seq,
            1,
            scene::EXTENT,
            camera,
            seq * 33_333_333,
            ao::Quality::Low,
            false,
        ),
        settings: Settings {
            radius_m: 3.75,
            thickness_m: 0.16,
            bounce: 1.,
            sky: 1.,
            quality,
        },
    }
}
fn inputs(f: Frame) -> Inputs {
    let p = |i, r, fmt| Proven {
        stamp: f.geometry.stamp,
        role: r,
        view: View {
            resource: NonZeroU64::new(i).unwrap(),
            format: fmt,
            extent: f.geometry.extent,
            mip: 0,
            slice: 0,
            samples: 1,
        },
    };
    let v = Format::Float4;
    Inputs {
        depth: p(1, Role::Depth, Format::DepthR32Float),
        normal: p(2, Role::WorldNormal, v),
        direct: p(3, Role::DirectRadiance, v),
        albedo: p(4, Role::DiffuseAlbedo, v),
        sky: p(5, Role::ExplicitSky, v),
        base: p(6, Role::LinearBase, v),
        motion: Some(p(7, Role::Motion, v)),
    }
}
fn active(f: Frame, p: Option<Frame>, i: Inputs) -> diffuse::Work {
    let Action::Gather(w) = diffuse::select(true, f, Some(i), p).unwrap() else {
        panic!("expected active diffuse")
    };
    w
}
fn planning_matches(f: Frame, prior: Option<Frame>, motion: MotionSchedule, work: diffuse::Work) {
    let plan = diffuse::plan_history(true, f, prior, motion)
        .unwrap()
        .unwrap();
    assert_eq!(plan.history(), work.history());
    assert_eq!(plan.resolve_constants(), work.resolve_constants());
}
#[test]
fn additive_exact_abi_and_independent_lane_admission() {
    assert_eq!(
        Layout::DiffuseOwnedLab.abi(),
        "gge.d3d11.diffuse-owned-lab.v1"
    );
    assert_eq!(
        Layout::DiffuseOwnedLab
            .specs()
            .iter()
            .map(|s| s.entry)
            .collect::<Vec<_>>(),
        ["CSDiffuseGather", "CSDiffuseTemporal", "CSDiffuseComposite"]
    );
    assert_eq!(Layout::SsrOwnedLab.specs().len(), 3);
    for (q, k) in [
        (Quality::Low, [4, 2]),
        (Quality::Balanced, [8, 2]),
        (Quality::High, [8, 4]),
    ] {
        let f = frame(2, [0.; 3], q);
        let g = f.gather_constants().unwrap();
        let u = |i: usize| u32::from_le_bytes(g[i * 4..(i + 1) * 4].try_into().unwrap());
        assert_eq!(g.len(), 48);
        assert_eq!([u(8), u(9), u(10), u(11)], [32, 24, k[0], k[1]]);
        let prior = Some(frame(1, [0.; 3], q));
        let w = active(f, prior, inputs(f));
        assert_eq!(w.history(), History::Reproject);
        planning_matches(f, prior, MotionSchedule::Scheduled, w);
        let wire = w.resolve_constants();
        assert_eq!(wire.len(), 64);
        assert_eq!(&wire[56..60], &1u32.to_le_bytes());
        assert_eq!(&wire[60..64], &3u32.to_le_bytes());
        let mut f2 = f;
        f2.settings.bounce = 0.;
        let cold = active(f2, None, inputs(f2));
        assert_eq!(cold.history(), History::NoPrior);
        planning_matches(f2, None, MotionSchedule::Scheduled, cold);
        assert_eq!(&cold.resolve_constants()[60..64], &2u32.to_le_bytes());
        f2 = f;
        f2.settings.sky = 0.;
        let cold = active(f2, None, inputs(f2));
        assert_eq!(cold.history(), History::NoPrior);
        planning_matches(f2, None, MotionSchedule::Scheduled, cold);
        assert_eq!(&cold.resolve_constants()[60..64], &1u32.to_le_bytes());
    }
    let a = frame(1, [0.; 3], Quality::Balanced);
    let mut b = frame(2, [0.; 3], Quality::Balanced);
    b.settings.radius_m = f32::NAN;
    assert_eq!(diffuse::select(false, b, None, None), Ok(Action::Original));
    assert_eq!(
        diffuse::plan_history(false, b, None, MotionSchedule::Scheduled),
        Ok(None)
    );
    assert_eq!(
        diffuse::select(true, b, None, None),
        Err(Refusal::InvalidSettings)
    );
    assert_eq!(
        diffuse::plan_history(true, b, None, MotionSchedule::Scheduled),
        Err(Refusal::InvalidSettings)
    );
    b = frame(2, [0.; 3], Quality::Balanced);
    b.settings.bounce = 0.;
    b.settings.sky = 0.;
    assert_eq!(diffuse::select(true, b, None, None), Ok(Action::Original));
    assert_eq!(
        diffuse::plan_history(true, b, None, MotionSchedule::Scheduled),
        Ok(None)
    );
    b = frame(2, [0.; 3], Quality::Balanced);
    let i = inputs(b);
    // A proposed warm plan cannot satisfy native input evidence.
    assert_eq!(
        diffuse::plan_history(true, b, Some(a), MotionSchedule::Scheduled)
            .unwrap()
            .unwrap()
            .history(),
        History::Reproject
    );
    assert_eq!(
        diffuse::select(true, b, None, Some(a)),
        Err(Refusal::MissingInputs)
    );
    let mut bad = i;
    bad.direct.view.resource = i.base.view.resource;
    assert_eq!(
        diffuse::select(true, b, Some(bad), Some(a)),
        Err(Refusal::AliasedViews)
    );
    bad = i;
    bad.sky.role = Role::LinearBase;
    assert_eq!(
        diffuse::select(true, b, Some(bad), Some(a)),
        Err(Refusal::StaleEvidence)
    );
    bad = i;
    bad.motion = None;
    let w = active(b, Some(a), bad);
    assert_eq!(w.history(), History::Motion);
    planning_matches(b, Some(a), MotionSchedule::Unavailable, w);
    b.geometry.camera_cut = true;
    let w = active(b, Some(a), inputs(b));
    assert_eq!(w.history(), History::Cut);
    planning_matches(b, Some(a), MotionSchedule::Scheduled, w);
    b.geometry.camera_cut = false;
    b.settings.sky = 0.;
    let w = active(b, Some(a), inputs(b));
    assert_eq!(w.history(), History::Settings);
    planning_matches(b, Some(a), MotionSchedule::Scheduled, w);
}
struct Owned {
    d: Vec<f32>,
    n: Vec<[f32; 4]>,
    direct: Vec<[f32; 4]>,
    albedo: Vec<[f32; 4]>,
    sky: Vec<[f32; 4]>,
    base: Vec<[f32; 4]>,
    truth: Vec<scene::Pixel>,
}
impl Owned {
    fn scene(f: Frame) -> Self {
        let truth = scene::pixels(f.geometry);
        let (direct, albedo, sky) = chart::chart(f);
        Self {
            d: truth.iter().map(|p| p.depth).collect(),
            n: truth.iter().map(|p| p.normal).collect(),
            base: truth.iter().map(|p| p.original).collect(),
            direct,
            albedo,
            sky,
            truth,
        }
    }
    fn surface(&self) -> Surface<'_> {
        Surface {
            depth: &self.d,
            normals: &self.n,
            direct: &self.direct,
            albedo: &self.albedo,
            sky: &self.sky,
            base: &self.base,
        }
    }
    fn gather(&self, f: Frame) -> (Vec<[f32; 4]>, Vec<[f32; 4]>, [u32; 3]) {
        let e = f.geometry.extent;
        let mut b = Vec::new();
        let mut s = Vec::new();
        let mut counts = [0; 3];
        let k = f.settings.quality.kernel();
        for i in 0..self.d.len() {
            let px = [i as u32 % e[0], i as u32 / e[0]];
            let r = diffuse::gather(f, px, self.surface()).unwrap();
            assert!(r.bounce[3] + r.sky[3] <= f64::from(k[0] * k[1]));
            if r.bounce[..3].iter().any(|&v| v > 0.) {
                counts[0] += 1;
            }
            if r.sky[..3].iter().any(|&v| v > 0.) {
                counts[1] += 1;
            }
            counts[2] += r.blocked;
            if self.truth[i].kind == scene::Kind::Sky {
                assert_eq!(r.bounce, [0.; 4]);
                assert_eq!(r.sky, [0.; 4]);
            }
            b.push(r.bounce.map(|x| x as f32));
            s.push(r.sky.map(|x| x as f32));
        }
        (b, s, counts)
    }
}
#[test]
fn actual_analytic_geometry_separate_bounce_and_sky_motion_and_occlusion() {
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let a = frame(1, [0.; 3], q);
        let b = frame(2, [0.15, 0., 0.], q);
        let current = Owned::scene(b);
        let prior = Owned::scene(a);
        let (old_b, old_s, old_counts) = prior.gather(a);
        let (fresh_b, fresh_s, counts) = current.gather(b);
        assert!(
            counts.into_iter().all(|n| n > 0) && old_counts.iter().take(2).all(|&n| n > 0),
            "{q:?} counts {counts:?}, old {old_counts:?}"
        );
        let mut b_only = b;
        b_only.settings.sky = 0.;
        let (bb, ss, _) = current.gather(b_only);
        assert_eq!(bb, fresh_b);
        assert!(ss.iter().all(|&v| v == [0.; 4]));
        let mut s_only = b;
        s_only.settings.bounce = 0.;
        let (bb, ss, _) = current.gather(s_only);
        assert_eq!(ss, fresh_s);
        assert!(bb.iter().all(|&v| v == [0.; 4]));
        // Match the native malformed-wire diagnostic's positive-capable resized scene.
        let mut resize = frame(16, [0.25, 0., 0.], q);
        resize.geometry.extent = [33, 25];
        let mut diagnostic = Owned::scene(resize);
        let (_, ds, dc) = diagnostic.gather(resize);
        assert!(
            dc.into_iter().all(|n| n > 0),
            "{q:?} resized diagnostic {dc:?}"
        );
        diagnostic.direct.fill([f32::NAN, 0., 0., 1.]);
        let (db, sky, _) = diagnostic.gather(resize);
        assert!(db.iter().all(|v| *v == [0.; 4]));
        assert_eq!(sky, ds);
        let (direct, _, _) = chart::chart(resize);
        diagnostic.direct = direct;
        diagnostic.sky.fill([0.; 4]);
        let (known_bounce, s, _) = diagnostic.gather(resize);
        assert!(s.iter().all(|v| *v == [0.; 4]));
        assert!(known_bounce.iter().any(|v| v[..3].iter().any(|&v| v > 0.)));
        let e = b.geometry.extent;
        let m: Vec<_> = current
            .truth
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                scene::motion(
                    b.geometry,
                    Some((a.geometry, &prior.d)),
                    i as u32 % e[0],
                    i as u32 / e[0],
                    p,
                )
            })
            .collect();
        let w = active(b, Some(a), inputs(b));
        let mut lane_admitted = [0; 2];
        let mut reject = 0;
        let mut shifted = 0;
        for i in 0..current.d.len() {
            let px = [i as u32 % e[0], i as u32 / e[0]];
            let r = diffuse::resolve(
                w,
                px,
                Layers {
                    bounce: &fresh_b,
                    sky: &fresh_s,
                    surface: current.surface(),
                },
                Some(&m),
                Some(Layers {
                    bounce: &old_b,
                    sky: &old_s,
                    surface: prior.surface(),
                }),
            )
            .unwrap();
            for (j, a) in lane_admitted.iter_mut().enumerate() {
                if r.diagnostic[j + 2] == 4. {
                    *a += 1;
                }
            }
            if r.diagnostic[2..].iter().any(|v| [1., 2., 3.].contains(v)) {
                reject += 1;
            }
            if r.diagnostic[..2] != [f64::from(px[0]), f64::from(px[1])]
                && r.diagnostic[2..].contains(&4.)
            {
                shifted += 1;
            }
            if fresh_b[i][..3] == [0.; 3] {
                assert_eq!(r.bounce[..3], [0.; 3]);
            }
            if fresh_s[i][..3] == [0.; 3] {
                assert_eq!(r.sky[..3], [0.; 3]);
            }
            let c = diffuse::composite(
                current.base[i],
                r.bounce.map(|v| v as f32),
                r.sky.map(|v| v as f32),
            );
            assert_eq!(c[3], f64::from(current.base[i][3]));
        }
        assert!(
            lane_admitted.into_iter().all(|v| v > 0) && reject > 0 && shifted > 0,
            "{q:?} admit {lane_admitted:?}, reject {reject}, shifted {shifted}"
        );
    }
}
#[test]
fn no_unseen_or_unknown_radiance_and_exact_independent_composite() {
    let f = frame(1, [0.; 3], Quality::High);
    let mut s = Owned::scene(f);
    let (b, sky, counts) = s.gather(f);
    assert!(counts[0] > 0 && counts[1] > 0);
    s.direct.fill([0.; 4]);
    let (zero, known_sky, _) = s.gather(f);
    assert!(zero.iter().all(|&v| v == [0.; 4]));
    assert_eq!(known_sky, sky);
    s.sky.fill([0.; 4]);
    let (zero, zero_sky, _) = s.gather(f);
    assert!(zero.iter().chain(&zero_sky).all(|&v| v == [0.; 4]));
    assert!(b.iter().any(|v| v[0] > 0.));
    let src = [1., 2., 3., 0.5];
    assert_eq!(
        diffuse::composite(src, [0.25, 0.5, 1., 2.], [0.125, 0.25, 0.5, 1.]),
        [1.375, 2.75, 4.5, 0.5]
    );
    assert_eq!(
        diffuse::composite(src, [1., 1., 1., 0.], [0.125, 0.25, 0.5, 1.]),
        [1.125, 2.25, 3.5, 0.5]
    );
    assert_eq!(
        diffuse::composite(src, [0.; 4], [0.; 4]),
        src.map(f64::from)
    );
}
#[test]
fn separate_prior_rgb_blend_support_illumination_and_binary32_motion_rejection() {
    let mut p = frame(1, [0.; 3], Quality::Balanced);
    p.geometry.extent = [8, 3];
    p.geometry.projection = ao::Projection {
        near: 1.,
        far: 4.,
        tan_half_fov: [1., 1.],
    };
    let mut c = p;
    c.geometry.stamp = frame(2, [0.; 3], Quality::Balanced).geometry.stamp;
    c.geometry.clock_ns += 33_333_333;
    let work = active(c, Some(p), inputs(c));
    let depth = [0.75; 24];
    let normals = [[0., 0., -1., 1.]; 24];
    let albedo = [[0.625, 0.5, 0.375, 1.]; 24];
    let rad = [[0.; 4]; 24];
    let base = [[1., 2., 3., 1.]; 24];
    let source = Surface {
        depth: &depth,
        normals: &normals,
        direct: &rad,
        albedo: &albedo,
        sky: &rad,
        base: &base,
    };
    let b = [0.125, 0.25, 0.375, 4.];
    let sky = [0.25, 0.125, 0.0625, 2.];
    let mut bounce = [b; 24];
    bounce[10][0] = 0.25;
    let mut skylight = [sky; 24];
    skylight[10][0] = 0.375;
    let pb = [0.15625, 0.25, 0.375, 4.];
    let ps = [0.3125, 0.125, 0.0625, 2.];
    let mut motion = [[0., 0., 1., 4.]; 24];
    let run = |m: &[[f32; 4]; 24], old_b: [f32; 4], old_s: [f32; 4], prior: Surface<'_>| {
        diffuse::resolve(
            work,
            [3, 1],
            Layers {
                bounce: &bounce,
                sky: &skylight,
                surface: source,
            },
            Some(m),
            Some(Layers {
                bounce: &[old_b; 24],
                sky: &[old_s; 24],
                surface: prior,
            }),
        )
        .unwrap()
    };
    let positive = run(&motion, pb, ps, source);
    assert_eq!(positive.bounce, [0.14453125, 0.25, 0.375, 4.]);
    assert_eq!(positive.sky, [0.2890625, 0.125, 0.0625, 2.]);
    assert_eq!(positive.diagnostic, [3., 1., 4., 4.]);
    let reject = run(&motion, pb, [1., 0.125, 0.0625, 2.], source);
    assert_eq!(reject.bounce, positive.bounce);
    assert_eq!(reject.sky, sky.map(f64::from));
    assert_eq!(reject.diagnostic, [3., 1., 4., 3.]);
    let reject = run(&motion, [0.15625, 0.25, 0.375, 13.], ps, source);
    assert_eq!(reject.bounce, b.map(f64::from));
    assert_eq!(reject.sky, positive.sky);
    assert_eq!(reject.diagnostic, [3., 1., 3., 4.]);
    motion[11][0] = 0.015625;
    assert_eq!(run(&motion, pb, ps, source), positive);
    motion[11][0] = 0.0157;
    assert_eq!(run(&motion, pb, ps, source).diagnostic, [-1., -1., 1., 1.]);
    motion[11][0] = 0.;
    let mut old_albedo = albedo;
    old_albedo[11][0] = 0.5;
    assert_eq!(
        run(
            &motion,
            pb,
            ps,
            Surface {
                albedo: &old_albedo,
                ..source
            }
        )
        .diagnostic,
        [-1., -1., 2., 2.]
    );
    // Malformed back-facing receiver must never retain synthetic injected RGB in fresh/history.
    let mut wrong_n = normals;
    wrong_n[11] = [0., 0., 1., 1.];
    let rejected = diffuse::resolve(
        work,
        [3, 1],
        Layers {
            bounce: &bounce,
            sky: &skylight,
            surface: Surface {
                normals: &wrong_n,
                ..source
            },
        },
        Some(&motion),
        Some(Layers {
            bounce: &[pb; 24],
            sky: &[ps; 24],
            surface: source,
        }),
    )
    .unwrap();
    assert_eq!(rejected.bounce, [0.; 4]);
    assert_eq!(rejected.sky, [0.; 4]);
    assert_eq!(rejected.diagnostic, [-1., -1., 0., 0.]);
}
#[test]
fn positive_subnormal_strength_is_canonical_off_and_inactive_channels_keep_exact_base_bits() {
    let mut f = frame(2, [0.; 3], Quality::Balanced);
    let source = Owned::scene(f);
    f.settings.bounce = f32::from_bits(1);
    f.settings.sky = f32::from_bits(0x007fffff);
    assert_eq!(f.settings.lane_mask(), 0);
    assert_eq!(diffuse::select(true, f, None, None), Ok(Action::Original));
    assert_eq!(
        diffuse::plan_history(true, f, None, MotionSchedule::Scheduled),
        Ok(None)
    );
    let wire = f.gather_constants().unwrap();
    assert_eq!(&wire[24..32], &[0; 8]);
    let (b, s, _) = source.gather(f);
    assert!(b.iter().chain(&s).all(|&v| v == [0.; 4]));
    f.settings.bounce = f32::MIN_POSITIVE;
    assert_eq!(f.settings.lane_mask(), 1);
    let wire = f.gather_constants().unwrap();
    assert_eq!(&wire[24..28], &f32::MIN_POSITIVE.to_le_bytes());
    assert_eq!(&wire[28..32], &[0; 4]);
    let w = active(f, None, inputs(f));
    assert_eq!(&w.resolve_constants()[60..64], &1u32.to_le_bytes());
    let (b, s, _) = source.gather(f);
    assert!(b.iter().any(|v| v[3] > 0.));
    assert!(s.iter().all(|&v| v == [0.; 4]));
    let mut old = f;
    old.geometry.stamp = frame(1, [0.; 3], Quality::Balanced).geometry.stamp;
    old.geometry.clock_ns -= 33_333_333;
    old.settings.sky = 0.;
    let w = active(f, Some(old), inputs(f));
    assert_eq!(w.history(), History::Reproject);
    planning_matches(f, Some(old), MotionSchedule::Scheduled, w);
    let neg = f32::from_bits(0x80000001);
    let mut invalid = f;
    invalid.settings.bounce = neg;
    invalid.settings.sky = 1.;
    assert_eq!(
        diffuse::select(true, invalid, Some(inputs(invalid)), None),
        Err(Refusal::InvalidSettings)
    );
    invalid = f;
    invalid.settings.sky = neg;
    invalid.settings.bounce = 1.;
    assert_eq!(
        diffuse::select(true, invalid, Some(inputs(invalid)), None),
        Err(Refusal::InvalidSettings)
    );
    let full = frame(2, [0.; 3], Quality::High);
    let mut sources = Owned::scene(full);
    let (_, sky_before, counts) = sources.gather(full);
    assert!(counts[0] > 0 && counts[1] > 0);
    sources.direct.fill([neg, 0.5, 0.5, 1.]);
    let (zero, sky_after, _) = sources.gather(full);
    assert!(zero.iter().all(|&v| v == [0.; 4]));
    assert_eq!(sky_before, sky_after);
    let mut sources = Owned::scene(full);
    sources.albedo.fill([neg, 0.5, 0.5, 1.]);
    let (zero_b, zero_s, _) = sources.gather(full);
    assert!(zero_b.iter().chain(&zero_s).all(|&v| v == [0.; 4]));
    let mut sources = Owned::scene(full);
    sources.sky.fill([neg, 0.5, 0.5, 1.]);
    let (bounce, zero_s, _) = sources.gather(full);
    assert!(zero_s.iter().all(|&v| v == [0.; 4]));
    assert!(bounce.iter().any(|v| v[..3].iter().any(|&v| v > 0.)));
    let raw = [-0.0, f32::from_bits(1), 0.5, -0.0];
    let bits = raw.map(f32::to_bits);
    assert_eq!(
        diffuse::composite(raw, [0.; 4], [0.; 4]).map(|v| (v as f32).to_bits()),
        bits
    );
    let want = [-0.0, f32::from_bits(1), 0.75, -0.0f32].map(f32::to_bits);
    assert_eq!(
        diffuse::composite(raw, [f32::from_bits(1), 0., 0.25, 1.], [0.; 4])
            .map(|v| (v as f32).to_bits()),
        want
    );
}
