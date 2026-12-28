#[allow(
    dead_code,
    reason = "reuse exact independent world-plane fixture; not every AO helper is SSR-specific"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, Refusal, View},
    ssr::{
        self, Action, Frame, History, Inputs, Layers, MotionSchedule, Proven, Quality, Role,
        Settings, Surface,
    },
};
use std::num::NonZeroU64;
fn frame(seq: u64, origin: [f32; 3], quality: Quality) -> Frame {
    Frame {
        geometry: scene::frame(
            seq,
            1,
            scene::EXTENT,
            origin,
            seq * 33_333_333,
            ao::Quality::Low,
            false,
        ),
        settings: Settings {
            distance_m: 8.,
            thickness_m: 0.25,
            strength: 1.,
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
    Inputs {
        depth: p(1, Role::Depth, Format::DepthR32Float),
        normal: p(2, Role::WorldNormal, Format::Float4),
        material: p(3, Role::Material, Format::Float4),
        base: p(4, Role::LinearBase, Format::Float4),
        motion: Some(p(5, Role::Motion, Format::Float4)),
    }
}
fn active(f: Frame, old: Option<Frame>, i: Inputs) -> ssr::Work {
    let Action::Trace(w) = ssr::select(true, f, Some(i), old).unwrap() else {
        panic!("expected active SSR")
    };
    w
}
fn planning_matches(f: Frame, prior: Option<Frame>, motion: MotionSchedule, work: ssr::Work) {
    let plan = ssr::plan_history(true, f, prior, motion).unwrap().unwrap();
    assert_eq!(plan.history(), work.history());
    assert_eq!(plan.resolve_constants(), work.resolve_constants());
}
#[test]
fn additive_exact_wire_and_admission() {
    assert_eq!(Layout::SsrOwnedLab.abi(), "gge.d3d11.ssr-owned-lab.v1");
    assert_eq!(
        Layout::SsrOwnedLab
            .specs()
            .iter()
            .map(|s| s.entry)
            .collect::<Vec<_>>(),
        ["CSSsrTrace", "CSSsrTemporal", "CSSsrComposite"]
    );
    assert_eq!(Layout::AoOwnedLab.specs().len(), 3);
    for (q, n) in [
        (Quality::Low, 16),
        (Quality::Balanced, 32),
        (Quality::High, 64),
    ] {
        let f = frame(2, [0.; 3], q);
        let wire = f.trace_constants().unwrap();
        let u = |i: usize| u32::from_le_bytes(wire[i * 4..(i + 1) * 4].try_into().unwrap());
        assert_eq!(wire.len(), 48);
        assert_eq!([u(8), u(9), u(10), u(11)], [32, 24, n, 5]);
        assert_eq!(f32::from_bits(u(4)), 8.);
        assert_eq!(f32::from_bits(u(5)), 0.25);
        let prior = Some(frame(1, [0.; 3], q));
        let w = active(f, prior, inputs(f));
        assert_eq!(w.history(), History::Reproject);
        planning_matches(f, prior, MotionSchedule::Scheduled, w);
        let cold = active(f, None, inputs(f));
        assert_eq!(cold.history(), History::NoPrior);
        planning_matches(f, None, MotionSchedule::Scheduled, cold);
        let wire = w.resolve_constants();
        assert_eq!(wire.len(), 64);
        assert_eq!(&wire[56..60], &1u32.to_le_bytes());
        assert_eq!(&wire[28..32], &ssr::HISTORY_WEIGHT.to_le_bytes());
    }
    let mut f = frame(2, [0.; 3], Quality::Low);
    f.settings.distance_m = f32::NAN;
    assert_eq!(ssr::select(false, f, None, None), Ok(Action::Original));
    assert_eq!(
        ssr::plan_history(false, f, None, MotionSchedule::Scheduled),
        Ok(None)
    );
    assert_eq!(
        ssr::select(true, f, None, None),
        Err(Refusal::InvalidSettings)
    );
    assert_eq!(
        ssr::plan_history(true, f, None, MotionSchedule::Scheduled),
        Err(Refusal::InvalidSettings)
    );
    f = frame(2, [0.; 3], Quality::Low);
    f.settings.strength = 0.;
    assert_eq!(ssr::select(true, f, None, None), Ok(Action::Original));
    assert_eq!(
        ssr::plan_history(true, f, None, MotionSchedule::Scheduled),
        Ok(None)
    );
    f = frame(2, [0.; 3], Quality::Low);
    let prior = frame(1, [0.; 3], Quality::Low);
    // A proposed warm plan cannot satisfy native input evidence.
    assert_eq!(
        ssr::plan_history(true, f, Some(prior), MotionSchedule::Scheduled)
            .unwrap()
            .unwrap()
            .history(),
        History::Reproject
    );
    assert_eq!(
        ssr::select(true, f, None, Some(prior)),
        Err(Refusal::MissingInputs)
    );
    let i = inputs(f);
    let mut bad = i;
    bad.material.role = Role::LinearBase;
    assert_eq!(
        ssr::select(true, f, Some(bad), Some(prior)),
        Err(Refusal::StaleEvidence)
    );
    bad = i;
    bad.material.view.resource = i.base.view.resource;
    assert_eq!(
        ssr::select(true, f, Some(bad), Some(prior)),
        Err(Refusal::AliasedViews)
    );
    bad = i;
    bad.depth.view.format = Format::Float4;
    assert_eq!(
        ssr::select(true, f, Some(bad), Some(prior)),
        Err(Refusal::InvalidViews)
    );
    bad = i;
    bad.motion = None;
    let w = active(f, Some(prior), bad);
    assert_eq!(w.history(), History::Motion);
    planning_matches(f, Some(prior), MotionSchedule::Unavailable, w);
    let mut f2 = f;
    f2.geometry.camera_cut = true;
    let w = active(f2, Some(prior), inputs(f2));
    assert_eq!(w.history(), History::Cut);
    planning_matches(f2, Some(prior), MotionSchedule::Scheduled, w);
    f2 = f;
    f2.settings.thickness_m = 0.125;
    let w = active(f2, Some(prior), inputs(f2));
    assert_eq!(w.history(), History::Settings);
    planning_matches(f2, Some(prior), MotionSchedule::Scheduled, w);
    f2 = frame(4, [0.; 3], Quality::Low);
    let w = active(f2, Some(prior), inputs(f2));
    assert_eq!(w.history(), History::Sequence);
    planning_matches(f2, Some(prior), MotionSchedule::Scheduled, w);
    f2 = frame(2, [0.; 3], Quality::Low);
    f2.geometry.clock_ns = 500_000_000;
    let w = active(f2, Some(prior), inputs(f2));
    assert_eq!(w.history(), History::Clock);
    planning_matches(f2, Some(prior), MotionSchedule::Scheduled, w);
    f2 = frame(2, [1.75, 0., 0.], Quality::Low);
    let w = active(f2, Some(prior), inputs(f2));
    assert_eq!(w.history(), History::Camera);
    planning_matches(f2, Some(prior), MotionSchedule::Scheduled, w);
    f2 = f;
    f2.geometry.stamp.generation = NonZeroU64::new(2).unwrap();
    let w = active(f2, Some(prior), inputs(f2));
    assert_eq!(w.history(), History::Generation);
    planning_matches(f2, Some(prior), MotionSchedule::Scheduled, w);

    // Unlike diffuse's effective lane controls, the old SSR selector keeps
    // raw finite positive strength and raw settings equality.
    f2 = f;
    f2.settings.strength = f32::from_bits(1);
    let mut previous = prior;
    previous.settings.strength = 0.;
    let w = active(f2, Some(previous), inputs(f2));
    assert_eq!(w.history(), History::Settings);
    planning_matches(f2, Some(previous), MotionSchedule::Scheduled, w);
}
struct Owned {
    depth: Vec<f32>,
    normal: Vec<[f32; 4]>,
    material: Vec<[f32; 4]>,
    base: Vec<[f32; 4]>,
    truth: Vec<scene::Pixel>,
}
impl Owned {
    fn scene(f: Frame) -> Self {
        let truth = scene::pixels(f.geometry);
        Self {
            depth: truth.iter().map(|p| p.depth).collect(),
            normal: truth.iter().map(|p| p.normal).collect(),
            material: truth
                .iter()
                .map(|p| match p.kind {
                    scene::Kind::Floor => [0.125, 0.65, 1., 0.],
                    scene::Kind::Sky => [0.; 4],
                    _ => [0.75, 0., 1., 0.],
                })
                .collect(),
            base: truth.iter().map(|p| p.original).collect(),
            truth,
        }
    }
    fn surface(&self) -> Surface<'_> {
        Surface {
            depth: &self.depth,
            normals: &self.normal,
            materials: &self.material,
            base: &self.base,
        }
    }
    fn trace(&self, f: Frame) -> (Vec<[f32; 4]>, Vec<[f32; 4]>, usize) {
        let e = f.geometry.extent;
        let mut count = 0;
        let mut c = Vec::new();
        let mut h = Vec::new();
        for i in 0..self.depth.len() {
            let px = [i as u32 % e[0], i as u32 / e[0]];
            let r = ssr::trace(f, px, self.surface()).unwrap();
            assert!(r.coarse_steps <= f.settings.quality.steps());
            if r.hit[3] == 1. {
                count += 1;
                assert_eq!(self.truth[i].kind, scene::Kind::Floor);
                let j = r.hit[1] as usize * e[0] as usize + r.hit[0] as usize;
                assert_ne!(self.truth[j].kind, scene::Kind::Sky);
                assert_eq!(&r.color[..3], &self.base[j].map(f64::from)[..3]);
                assert!(r.color[3] > 0. && r.color[3] <= 1.);
            } else {
                assert_eq!(r.color, [0.; 4]);
            }
            c.push(r.color.map(|x| x as f32));
            h.push(r.hit.map(|x| x as f32));
        }
        (c, h, count)
    }
}
#[test]
fn actual_analytic_geometry_trace_and_motion_all_qualities() {
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let a = frame(1, [0.; 3], q);
        let b = frame(2, [0.15, 0., 0.], q);
        let first = Owned::scene(a);
        let next = Owned::scene(b);
        let (old, oh, old_count) = first.trace(a);
        let (fresh, fh, count) = next.trace(b);
        assert!(old_count > 0 && count > 0, "{q:?}: {old_count}/{count}");
        let e = b.geometry.extent;
        let motion: Vec<_> = next
            .truth
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                scene::motion(
                    b.geometry,
                    Some((a.geometry, &first.depth)),
                    i as u32 % e[0],
                    i as u32 / e[0],
                    p,
                )
            })
            .collect();
        let plan = active(b, Some(a), inputs(b));
        let mut admitted = 0;
        let mut rejected = 0;
        let mut missing = 0;
        let mut shifted = 0;
        for i in 0..next.depth.len() {
            let px = [i as u32 % e[0], i as u32 / e[0]];
            let r = ssr::resolve(
                plan,
                px,
                Layers {
                    reflection: &fresh,
                    hit: &fh,
                    surface: next.surface(),
                },
                Some(&motion),
                Some(Layers {
                    reflection: &old,
                    hit: &oh,
                    surface: first.surface(),
                }),
            )
            .unwrap();
            if fh[i][3] == 0. {
                assert_eq!(r.color, [0.; 4]);
                missing += 1;
            } else if r.diagnostic[3] == 4. {
                admitted += 1;
                if r.diagnostic[1] != f64::from(px[0]) || r.diagnostic[2] != f64::from(px[1]) {
                    shifted += 1;
                }
            } else {
                assert_eq!(r.color, fresh[i].map(f64::from));
                rejected += 1;
            }
            let out = ssr::composite(next.base[i], next.material[i], r.color.map(|v| v as f32));
            assert_eq!(out[3], f64::from(next.base[i][3]));
            if fh[i][3] == 0. {
                assert_eq!(out, next.base[i].map(f64::from));
            }
        }
        assert!(
            admitted > 0 && rejected > 0 && missing > 0 && shifted > 0,
            "{q:?} admitted={admitted}, rejected={rejected}, missing={missing}, shifted={shifted}"
        );
    }
}
#[test]
fn roughness_off_and_invalid_material_are_not_a_reflection() {
    let f = frame(1, [0.; 3], Quality::High);
    let mut source = Owned::scene(f);
    let (fresh, _, count) = source.trace(f);
    assert!(count > 0);
    let i = fresh.iter().position(|v| v[3] > 0.).unwrap();
    let e = f.geometry.extent;
    let px = [i as u32 % e[0], i as u32 / e[0]];
    let old = ssr::trace(f, px, source.surface()).unwrap();
    source.material[i][0] = 0.5;
    let rough = ssr::trace(f, px, source.surface()).unwrap();
    assert_eq!(old.hit, rough.hit);
    assert!(rough.color[3] > 0. && rough.color[3] < old.color[3]);
    source.material[i][0] = 0.9;
    assert_eq!(ssr::trace(f, px, source.surface()).unwrap().color, [0.; 4]);
    source.material[i] = [0.1, 0.5, 0., 0.];
    assert_eq!(ssr::trace(f, px, source.surface()).unwrap().color, [0.; 4]);
    assert_eq!(
        ssr::composite([1., 2., 3., 0.5], [0.25, 0.5, 1., 0.], [3., 2., 1., 0.5]),
        [1.5, 2., 2.5, 0.5]
    );
    assert_eq!(
        ssr::composite([1., 2., 3., 0.5], [0.25, 0.5, 1., 0.], [0.; 4]),
        [1., 2., 3., 0.5]
    );
}
#[test]
fn dual_surface_prior_exact_wire_rejection_and_real_neighborhood_blend() {
    let mut p = frame(1, [0.; 3], Quality::Balanced);
    p.geometry.extent = [8, 3];
    p.geometry.projection = ao::Projection {
        near: 1.,
        far: 4.,
        tan_half_fov: [1., 1.],
    };
    let mut f = p;
    f.geometry.stamp = frame(2, [0.; 3], Quality::Balanced).geometry.stamp;
    f.geometry.clock_ns += 33_333_333;
    let work = active(f, Some(p), inputs(f));
    let e = f.geometry.extent;
    let d = [0.75; 24];
    let normals = [[0., 0., -1., 1.]; 24];
    let mats = [[0.125, 0.65, 1., 0.]; 24];
    let base = [[1., 0.5, 0.25, 0.75]; 24];
    let s = Surface {
        depth: &d,
        normals: &normals,
        materials: &mats,
        base: &base,
    };
    let z = ao::reconstruct(p.geometry.projection, e, [4, 1], 0.75)
        .unwrap()
        .unwrap()[2] as f32;
    let h = [4., 1., z, 1.];
    let mut fresh = [[0.5, 0.25, 0.125, 0.5]; 24];
    fresh[10][0] = 0.75;
    let old = [0.625, 0.25, 0.125, 0.75];
    let mut m = [[0., 0., 1., 4.]; 24];
    let check = |m: &[[f32; 4]; 24], prior: [f32; 4], ph: [f32; 4], old_s: Surface<'_>| {
        ssr::resolve(
            work,
            [3, 1],
            Layers {
                reflection: &fresh,
                hit: &[h; 24],
                surface: s,
            },
            Some(m),
            Some(Layers {
                reflection: &[prior; 24],
                hit: &[ph; 24],
                surface: old_s,
            }),
        )
        .unwrap()
    };
    let positive = check(&m, old, h, s);
    assert_eq!(positive.color, [0.578125, 0.25, 0.125, 0.5]);
    assert_eq!(positive.diagnostic, [0.625, 3., 1., 4.]);
    m[11][0] = 0.015625;
    assert_eq!(check(&m, old, h, s), positive);
    m[11][0] = 0.0157;
    assert_eq!(check(&m, old, h, s).diagnostic[3], 1.);
    m[11] = [0., 0., 1., 4.];
    m[12] = [0., 0., 0., 3.];
    assert_eq!(check(&m, old, h, s).diagnostic[3], 2.);
    m[12] = [0., 0., 1., 4.];
    assert_eq!(check(&m, old, [5., 1., z, 1.], s).diagnostic[3], 3.);
    assert_eq!(check(&m, [1., 0.25, 0.125, 0.75], h, s).diagnostic[3], 3.);
    let mut wrong_m = mats;
    wrong_m[12][0] = 0.5;
    assert_eq!(
        check(
            &m,
            old,
            h,
            Surface {
                materials: &wrong_m,
                ..s
            }
        )
        .diagnostic[3],
        2.
    );
    // Actual same-plane coordinates, same normal and stored depth, but a different
    // qualified hit material must not widen the center's reflected RGB history clamp.
    let mut center_hits = [h; 24];
    center_hits[10] = [5., 1., z, 1.];
    let mut boundary = mats;
    boundary[13][0] = 0.5;
    let check_clamp = |hits: &[[f32; 4]; 24], current: Surface<'_>| {
        ssr::resolve(
            work,
            [3, 1],
            Layers {
                reflection: &fresh,
                hit: hits,
                surface: current,
            },
            Some(&m),
            Some(Layers {
                reflection: &[old; 24],
                hit: &[h; 24],
                surface: s,
            }),
        )
        .unwrap()
    };
    let boundary_result = check_clamp(
        &center_hits,
        Surface {
            materials: &boundary,
            ..s
        },
    );
    assert_eq!(boundary_result.color, fresh[11].map(f64::from));
    assert_eq!(boundary_result.diagnostic, [0.625, 3., 1., 4.]);
    boundary[13] = [0.; 4];
    assert_eq!(
        check_clamp(
            &center_hits,
            Surface {
                materials: &boundary,
                ..s
            }
        ),
        boundary_result
    );
    center_hits[10] = [2., 1., z, 1.]; // neighbor self-hit
    assert_eq!(check_clamp(&center_hits, s), boundary_result);
    center_hits[11] = [3., 1., z, 1.]; // current self-hit is a miss, also with no history.
    let self_hit = check_clamp(&center_hits, s);
    assert_eq!(self_hit.color, [0.; 4]);
    assert_eq!(self_hit.diagnostic, [0., -1., -1., 0.]);
    let no_history = active(f, None, inputs(f));
    let self_fresh = ssr::resolve(
        no_history,
        [3, 1],
        Layers {
            reflection: &fresh,
            hit: &center_hits,
            surface: s,
        },
        None,
        None,
    )
    .unwrap();
    assert_eq!(self_fresh, self_hit);
    let mut miss = fresh;
    miss[11] = [0.; 4];
    let missing = ssr::resolve(
        work,
        [3, 1],
        Layers {
            reflection: &miss,
            hit: &[h; 24],
            surface: s,
        },
        Some(&m),
        Some(Layers {
            reflection: &[old; 24],
            hit: &[h; 24],
            surface: s,
        }),
    )
    .unwrap();
    assert_eq!(missing.color, [0.; 4]);
    assert_eq!(missing.diagnostic, [0., -1., -1., 0.]);
}
