#[path = "material_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact independent geometry chart without native GPU"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, View},
    material::{self, Action, Error, Frame, Inputs, Light, Pixel, Planner, Proven, Role},
};
use std::num::NonZeroU64;
fn frame(seq: u64) -> Frame {
    Frame {
        geometry: scene::frame(
            seq,
            1,
            scene::EXTENT,
            [0.; 3],
            seq * 10_000_000,
            ao::Quality::Low,
            false,
        ),
        strength: 1.,
        light: Light {
            to_light: [0., 0.6, -0.8],
            direct: [2., 1.5, 1.],
            ambient: [0.3, 0.4, 0.5],
        },
    }
}
fn inputs(f: Frame) -> Inputs {
    use Format::{DepthR32Float as D, Float4 as F};
    let p = |id, role, format| Proven {
        stamp: f.geometry.stamp,
        role,
        view: View {
            resource: NonZeroU64::new(id).unwrap(),
            format,
            extent: f.geometry.extent,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    Inputs {
        original: p(1, Role::Original, F),
        depth: p(2, Role::Depth, D),
        normal: p(3, Role::Normal, F),
        material: p(4, Role::Material, F),
        albedo: p(5, Role::Albedo, F),
        old_direct: p(6, Role::OldDirect, F),
        old_ambient: p(7, Role::OldAmbient, F),
        skin: p(8, Role::Skin, F),
    }
}
fn commit(p: &mut Planner, f: Frame) -> material::Work {
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("expected active")
    };
    p.commit(w).unwrap();
    w
}
fn normal_frame(seq: u64) -> Frame {
    let mut f = frame(seq);
    f.geometry.extent = [1, 1];
    f.light = Light {
        to_light: [0., 0., -1.],
        direct: [1.; 3],
        ambient: [0.5; 3],
    };
    f
}
fn pixel(class: u32) -> Pixel {
    Pixel {
        base: [0.5, 0.75, 1., 0.5],
        depth: 0.75,
        normal: [0., 0., -1., 1.],
        material: [class as f32, 0.5, if class == 2 { 1. } else { 0. }, 1.],
        albedo: [0.5, 0.6, 0.7, 0.],
        old_direct: [0.125, 0.125, 0.25, 0.],
        old_ambient: [0.125, 0.25, 0.25, 0.],
        skin: if class == 3 {
            [0.8, 0.5, 0.25, 0.5]
        } else {
            [0.; 4]
        },
    }
}
#[test]
fn exact_additive_abi_and_stale_zero_owner_proof() {
    assert_eq!(
        Layout::MaterialOwnedLab.abi(),
        "gge.d3d11.material-owned-lab.v1"
    );
    assert_eq!(Layout::LitWater.abi(), "gge.d3d11.lit-water.v1");
    assert_eq!(
        Layout::MaterialOwnedLab.specs()[0].entry,
        "CSMaterialLighting"
    );
    let mut p = Planner::default();
    let f = frame(1);
    let w = commit(&mut p, f);
    assert_eq!(w.constants().len(), material::CONSTANT_BYTES);
    assert_eq!(&w.constants()[72..80], &[0; 8]);
    assert_eq!(p.plan(false, f, None), Err(Error::Stale));
    assert_eq!(p.committed(), Some(w));
    let mut f = frame(2);
    f.strength = f32::from_bits(1);
    assert_eq!(p.plan(true, f, None), Ok(Action::Original));
    assert_eq!(p.committed(), None);
    let mut f = frame(3);
    f.light.direct[0] = -f32::from_bits(1);
    assert_eq!(
        p.plan(true, f, Some(inputs(f))),
        Err(Error::InvalidSettings)
    );
    let f = frame(4);
    let mut i = inputs(f);
    i.skin.role = Role::Albedo;
    assert_eq!(p.plan(true, f, Some(i)), Err(Error::StaleEvidence));
    let f = frame(5);
    let mut i = inputs(f);
    i.old_ambient.view.resource = i.old_direct.view.resource;
    assert_eq!(p.plan(true, f, Some(i)), Err(Error::Aliased));
    let f = frame(6);
    let Action::Apply(pending) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!()
    };
    let w = commit(&mut p, frame(7));
    assert_eq!(p.commit(pending), Err(Error::Uncommitted));
    assert_eq!(p.committed(), Some(w));
}
#[test]
fn exact_normal_incidence_ggx_diffuse_metal_and_skin_backlight() {
    let f = normal_frame(1);
    let w = commit(&mut Planner::default(), f);
    let pi = std::f64::consts::PI;
    let d = 1. / (pi * 0.5f64.powi(4));
    for class in 1..=3 {
        let p = pixel(class);
        let s = material::evaluate(w, [0, 0], p).unwrap();
        assert_eq!(s.diagnostic, [f64::from(class), 1., 1., 1.]);
        for k in 0..3 {
            let a = f64::from(p.albedo[k]);
            let f0 = if class == 2 { a } else { 0.04 };
            let coat = if class == 3 {
                0.5 + 0.25 * f64::from(p.skin[k])
            } else {
                1.
            };
            let diffuse = if class == 2 {
                0.
            } else {
                (1. - f0) * a / pi * coat
            };
            assert!((s.direct[k] - (diffuse + d * f0 / 4.)).abs() < 1e-12);
            assert!((s.ambient[k] - diffuse * 0.5).abs() < 1e-12);
            let residual =
                f64::from(p.base[k]) - f64::from(p.old_direct[k]) - f64::from(p.old_ambient[k]);
            assert!((s.color[k] - (residual + s.direct[k] + s.ambient[k])).abs() < 1e-10);
        }
        assert_eq!(s.color[3], 0.5);
    }
    let mut f = normal_frame(1);
    f.light.to_light = [0., 0., 1.];
    let w = commit(&mut Planner::default(), f);
    for class in 1..=3 {
        let p = pixel(class);
        let s = material::evaluate(w, [0, 0], p).unwrap();
        assert_eq!(s.diagnostic, [f64::from(class), -1., 1., 1.]);
        if class == 3 {
            for k in 0..3 {
                let expected = 0.96 * f64::from(p.albedo[k]) / pi * 0.25 * f64::from(p.skin[k]);
                assert!((s.direct[k] - expected).abs() < 1e-12);
            }
        } else {
            assert_eq!(s.direct, [0.; 4]);
        }
    }
}
#[test]
fn declared_normal_incidence_energy_partition_reference() {
    // Numerical hemispheric witness for declared bounded roughness values at
    // normal viewing, not a proof of arbitrary physical material completeness.
    let count = 2048;
    let mut f = normal_frame(1);
    f.light.ambient = [0.; 3];
    for cls in 1..=3 {
        for rough in [0.2, 0.5, 1.] {
            let mut p = pixel(cls);
            p.material[1] = rough;
            p.albedo = [1., 1., 1., 0.];
            let mut integral = [0.; 3];
            for i in 0..count {
                let z = (f64::from(i) + 0.5) / f64::from(count);
                let x = (1. - z * z).sqrt() as f32;
                for side in [1., -1.] {
                    f.light.to_light = [x, 0., -side * z as f32];
                    let w = commit(&mut Planner::default(), f);
                    let s = material::evaluate(w, [0, 0], p).unwrap();
                    for (k, v) in integral.iter_mut().enumerate() {
                        *v += s.direct[k] * 2. * std::f64::consts::PI / f64::from(count);
                    }
                }
            }
            assert!(
                integral
                    .into_iter()
                    .all(|v| v.is_finite() && (0. ..=1.006).contains(&v)),
                "{cls}/{rough}: {integral:?}"
            );
        }
    }
}
#[test]
fn component_authority_raw_adversarial_and_unknown_bits() {
    let w = commit(&mut Planner::default(), normal_frame(1));
    let p = pixel(3);
    let mut cases = Vec::new();
    let mut x = p;
    x.material[0] = 0.;
    cases.push(x);
    x = p;
    x.material[2] = f32::from_bits(1);
    cases.push(x);
    x = p;
    x.material[3] = f32::from_bits(1);
    cases.push(x);
    x = p;
    x.skin[3] = -f32::from_bits(1);
    cases.push(x);
    x = p;
    x.albedo[1] = f32::NAN;
    cases.push(x);
    x = p;
    x.old_direct[1] = -f32::from_bits(1);
    cases.push(x);
    x = p;
    x.old_direct[0] = x.base[0];
    x.old_ambient[0] = f32::MIN_POSITIVE;
    cases.push(x);
    x = p;
    x.depth = 1.;
    cases.push(x);
    x = p;
    x.normal = [0.; 4];
    cases.push(x);
    for bad in cases {
        let s = material::evaluate(w, [0, 0], bad).unwrap();
        assert_eq!(s.color, bad.base.map(f64::from));
        assert_eq!(s.diagnostic, [0.; 4]);
    }
    let mut x = pixel(0);
    x.base = [-0., f32::from_bits(1), 0., -0.];
    let s = material::evaluate(w, [0, 0], x).unwrap();
    assert_eq!(
        s.color.map(f64::to_bits),
        x.base.map(f64::from).map(f64::to_bits)
    );
}
#[test]
fn all_actual_authored_geometry_classes_and_unknown_across_movement_resize() {
    for (extent, origin) in [
        (scene::EXTENT, [0.; 3]),
        (scene::EXTENT, [0.1, 0.1, 0.1]),
        ([33, 25], [0.; 3]),
    ] {
        let mut f = frame(1);
        f.geometry.extent = extent;
        f.geometry.origin = origin;
        let w = commit(&mut Planner::default(), f);
        let image = chart::chart(f.geometry);
        let mut counts = [0usize; 4];
        for (i, p) in image.into_iter().enumerate() {
            let s = material::evaluate(w, [i as u32 % extent[0], i as u32 / extent[0]], p).unwrap();
            assert!(
                s.color
                    .into_iter()
                    .all(|x| x.is_finite() && (0. ..=64.).contains(&x))
            );
            assert_eq!(s.color[3], f64::from(p.base[3]));
            if s.diagnostic[3] == 1. {
                counts[s.diagnostic[0] as usize] += 1;
                assert!(
                    s.color[..3]
                        .iter()
                        .zip(p.base[..3].iter())
                        .any(|(&a, &b)| (a - f64::from(b)).abs() > 1e-6)
                );
            } else {
                counts[0] += 1;
                assert_eq!(s.color, p.base.map(f64::from));
            }
        }
        assert!(
            counts.into_iter().all(|n| n > 0),
            "{extent:?}/{origin:?} {counts:?}"
        );
    }
}
