#[path = "contact_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact independent world-plane fixture; not every AO helper is contact-specific"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, Refusal, View},
    contact::{self, Action, Frame, Inputs, Layers, Proven, Quality, Role, Settings, Surface},
    ssr::History,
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
            to_light: [0., 0.6, -0.8],
            distance_m: 1.75,
            thickness_m: 0.16,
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
    let v = Format::Float4;
    Inputs {
        depth: p(1, Role::Depth, Format::DepthR32Float),
        normal: p(2, Role::WorldNormal, v),
        mask: p(3, Role::ReceiverCasterMask, v),
        direct: p(4, Role::DirectLight, v),
        base: p(5, Role::LinearBase, v),
        motion: Some(p(6, Role::Motion, v)),
    }
}
fn active(f: Frame, p: Option<Frame>, i: Inputs) -> contact::Work {
    let Action::Trace(w) = contact::select(true, f, Some(i), p).unwrap() else {
        panic!("expected active contact")
    };
    w
}
#[test]
fn additive_exact_abi_known_light_mask_and_history_admission() {
    assert_eq!(
        Layout::ContactOwnedLab.abi(),
        "gge.d3d11.contact-owned-lab.v1"
    );
    assert_eq!(
        Layout::ContactOwnedLab
            .specs()
            .iter()
            .map(|s| s.entry)
            .collect::<Vec<_>>(),
        ["CSContactTrace", "CSContactTemporal", "CSContactComposite"]
    );
    assert_eq!(Layout::DiffuseOwnedLab.specs().len(), 3);
    for (q, k) in [
        (Quality::Low, 16),
        (Quality::Balanced, 32),
        (Quality::High, 64),
    ] {
        let f = frame(2, [0.; 3], q);
        let g = f.trace_constants().unwrap();
        let u = |i: usize| u32::from_le_bytes(g[i * 4..(i + 1) * 4].try_into().unwrap());
        assert_eq!(g.len(), 64);
        assert_eq!([u(12), u(13), u(14), u(15)], [32, 24, k, 4]);
        assert_eq!(f32::from_bits(u(5)), 0.6);
        assert_eq!(f32::from_bits(u(6)), -0.8);
        let w = active(f, Some(frame(1, [0.; 3], q)), inputs(f));
        assert_eq!(w.history(), History::Reproject);
        assert_eq!(w.resolve_constants().len(), 64);
        assert_eq!(&w.resolve_constants()[56..60], &1u32.to_le_bytes());
    }
    let a = frame(1, [0.; 3], Quality::Balanced);
    let mut b = frame(2, [0.; 3], Quality::Balanced);
    b.settings.to_light[1] = 0.5;
    assert_eq!(contact::select(false, b, None, None), Ok(Action::Original));
    assert_eq!(
        contact::select(true, b, None, None),
        Err(Refusal::InvalidSettings)
    );
    b = frame(2, [0.; 3], Quality::Balanced);
    b.settings.strength = f32::from_bits(1);
    assert_eq!(contact::select(true, b, None, None), Ok(Action::Original));
    assert_eq!(&b.trace_constants().unwrap()[28..32], &[0; 4]);
    b = frame(2, [0.; 3], Quality::Balanced);
    let i = inputs(b);
    assert_eq!(
        contact::select(true, b, None, None),
        Err(Refusal::MissingInputs)
    );
    let mut bad = i;
    bad.direct.view.resource = i.base.view.resource;
    assert_eq!(
        contact::select(true, b, Some(bad), None),
        Err(Refusal::AliasedViews)
    );
    bad = i;
    bad.mask.role = Role::LinearBase;
    assert_eq!(
        contact::select(true, b, Some(bad), None),
        Err(Refusal::StaleEvidence)
    );
    bad = i;
    bad.motion = None;
    assert_eq!(active(b, Some(a), bad).history(), History::Motion);
    b.geometry.camera_cut = true;
    assert_eq!(active(b, Some(a), inputs(b)).history(), History::Cut);
    b.geometry.camera_cut = false;
    b.settings.to_light = [0.6, 0., -0.8];
    assert_eq!(active(b, Some(a), inputs(b)).history(), History::Settings);

    // Optional finite angular disk is a distinct planned ABI, not a new
    // named test or a fabricated already-produced native source receipt.
    use gge_shader_pack::contact_disk::{self, LightDisk, Route};
    assert_eq!(
        Layout::ContactDiskOwnedLab.abi(),
        "gge.d3d11.contact-disk-owned-lab.v1"
    );
    assert_eq!(
        Layout::ContactDiskOwnedLab.specs()[0].entry,
        "CSContactDisk"
    );
    let mut f = frame(2, [0.; 3], Quality::Balanced);
    let disk = LightDisk {
        tangent: [1., 0., 0.],
        tangent_radius: 0.125,
    };
    let zero = LightDisk {
        tangent: [f32::NAN; 3],
        tangent_radius: 0.,
    };
    assert_eq!(contact_disk::plan(false, f, disk), Ok(Route::Original));
    for radius in [0., -0., f32::from_bits(1)] {
        assert_eq!(
            contact_disk::plan(
                true,
                f,
                LightDisk {
                    tangent_radius: radius,
                    ..zero
                }
            ),
            Ok(Route::Directional(f.trace_constants().unwrap()))
        );
    }
    assert!(
        contact_disk::plan(true, f, disk).is_err(),
        "no silent Balanced downgrade"
    );
    f.settings.quality = Quality::Low;
    let Route::Disk(wire) = contact_disk::plan(true, f, disk).unwrap() else {
        panic!("active exact disk wire")
    };
    assert_eq!(&wire[..64], &f.trace_constants().unwrap());
    assert_eq!(
        wire[64..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect::<Vec<_>>(),
        [1f32.to_bits(), 0, 0, 0.125f32.to_bits()]
    );
    let mut tiny = f;
    tiny.settings.strength = f32::from_bits(1);
    assert_eq!(contact_disk::plan(true, tiny, disk), Ok(Route::Original));
    tiny.settings.strength = f32::from_bits(0x80000001);
    assert!(contact_disk::plan(true, tiny, disk).is_err());
    for bad in [
        LightDisk {
            tangent: f.settings.to_light,
            ..disk
        },
        LightDisk {
            tangent_radius: f32::from_bits(0x80000001),
            ..disk
        },
        LightDisk {
            tangent_radius: f32::INFINITY,
            ..disk
        },
        LightDisk {
            tangent_radius: 0.25,
            ..disk
        },
    ] {
        assert!(contact_disk::plan(true, f, bad).is_err());
    }
}
struct Owned {
    d: Vec<f32>,
    n: Vec<[f32; 4]>,
    m: Vec<[f32; 4]>,
    direct: Vec<[f32; 4]>,
    base: Vec<[f32; 4]>,
    truth: Vec<scene::Pixel>,
}
impl Owned {
    fn scene(f: Frame) -> Self {
        let truth = scene::pixels(f.geometry);
        let (m, direct) = chart::chart(f);
        Self {
            d: truth.iter().map(|p| p.depth).collect(),
            n: truth.iter().map(|p| p.normal).collect(),
            base: truth.iter().map(|p| p.original).collect(),
            m,
            direct,
            truth,
        }
    }
    fn surface(&self) -> Surface<'_> {
        Surface {
            depth: &self.d,
            normals: &self.n,
            masks: &self.m,
            direct: &self.direct,
            base: &self.base,
        }
    }
    fn trace(&self, f: Frame) -> (Vec<[f32; 4]>, Vec<[f32; 4]>, [usize; 3]) {
        let e = f.geometry.extent;
        let mut shade = Vec::new();
        let mut hit = Vec::new();
        let mut counts = [0; 3];
        for i in 0..self.d.len() {
            let px = [i as u32 % e[0], i as u32 / e[0]];
            let r = contact::trace(f, px, self.surface()).unwrap();
            assert!(
                r.diagnostic[0] <= f64::from(f.settings.quality.steps())
                    && r.diagnostic[1] <= 4. * r.diagnostic[0]
            );
            if r.hit[3] == 1. {
                let target = r.hit[1] as usize * e[0] as usize + r.hit[0] as usize;
                assert!(matches!(
                    self.truth[target].kind,
                    scene::Kind::Contact | scene::Kind::FarOccluder
                ));
                // The distant foreground plate is outside the wall's metric radius.
                // Floor points genuinely closer to it may have a qualified contact.
                if self.truth[i].kind == scene::Kind::Wall {
                    assert_eq!(
                        self.truth[target].kind,
                        scene::Kind::Contact,
                        "unrelated far wall silhouette exceeded metric radius"
                    );
                }
                assert!(
                    self.truth[i].kind == scene::Kind::Wall
                        || self.truth[i].kind == scene::Kind::Floor
                );
                assert!(r.shade[0] < 1.);
                counts[0] += 1;
            } else {
                counts[1] += 1;
                assert_eq!(r.shade, [1., 0., 0., 0.]);
            }
            if r.diagnostic[1] > 0. {
                counts[2] += 1;
            }
            shade.push(r.shade.map(|x| x as f32));
            hit.push(r.hit.map(|x| x as f32));
        }
        (shade, hit, counts)
    }
}
#[test]
fn actual_analytic_contact_receiver_blocker_motion_and_far_fallback() {
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let a = frame(1, [0.; 3], q);
        let b = frame(2, [0.41, 0.06, 0.], q);
        let current = Owned::scene(b);
        let prior = Owned::scene(a);
        let (old, oh, oc) = prior.trace(a);
        let (fresh, fh, counts) = current.trace(b);
        assert!(
            counts[0] > 0 && counts[1] > 0 && oc[0] > 0,
            "{q:?}: before {oc:?} after {counts:?}"
        );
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
        let mut admitted = 0;
        let mut reject = 0;
        let mut shifted = 0;
        let mut newly_lit = 0;
        for i in 0..current.d.len() {
            let px = [i as u32 % e[0], i as u32 / e[0]];
            let r = contact::resolve(
                w,
                px,
                Layers {
                    shade: &fresh,
                    hit: &fh,
                    surface: current.surface(),
                },
                Some(&m),
                Some(Layers {
                    shade: &old,
                    hit: &oh,
                    surface: prior.surface(),
                }),
            )
            .unwrap();
            if fh[i][3] == 0. {
                assert_eq!(r.shade, [1., 0., 0., 0.]);
                if m[i][2] == 1. && m[i][3] == 4. {
                    let uv = std::array::from_fn::<_, 2, _>(|k| {
                        ((px[k] as f32 + 0.5) / e[k] as f32) + m[i][k]
                    });
                    if uv.into_iter().all(|v| (0. ..1.).contains(&v)) {
                        let prev = [
                            (uv[0] * e[0] as f32) as usize,
                            (uv[1] * e[1] as f32) as usize,
                        ];
                        if oh[prev[1] * e[0] as usize + prev[0]][3] == 1. {
                            newly_lit += 1;
                        }
                    }
                }
            } else if r.diagnostic[3] == 4. {
                admitted += 1;
                if r.diagnostic[1..3] != [f64::from(px[0]), f64::from(px[1])] {
                    shifted += 1;
                }
            } else {
                reject += 1;
                assert_eq!(r.shade, fresh[i].map(f64::from));
            }
            let c = contact::composite(
                current.base[i],
                current.direct[i],
                current.m[i],
                r.shade.map(|v| v as f32),
            );
            assert_eq!(c[3], f64::from(current.base[i][3]));
            if fh[i][3] == 0. {
                assert_eq!(c, current.base[i].map(f64::from));
            }
        }
        assert!(
            admitted > 0 && shifted > 0 && (reject > 0 || newly_lit > 0),
            "{q:?} admit={admitted} reject={reject} shifted={shifted} newly lit={newly_lit} trace={counts:?}"
        );
    }
}
#[test]
fn explicit_light_masks_and_exact_non_direct_fallback() {
    let f = frame(1, [0.; 3], Quality::High);
    let mut source = Owned::scene(f);
    let (shade, _hit, count) = source.trace(f);
    assert!(count[0] > 0);
    let i = shade.iter().position(|v| v[0] < 1.).unwrap();
    let e = f.geometry.extent;
    let px = [i as u32 % e[0], i as u32 / e[0]];
    source.m[i][0] = 0.;
    assert_eq!(
        contact::trace(f, px, source.surface()).unwrap().shade,
        [1., 0., 0., 0.]
    );
    let mut source = Owned::scene(f);
    source.m.iter_mut().for_each(|m| m[1] = 0.);
    let (neutral, _, counts) = source.trace(f);
    assert_eq!(counts[0], 0);
    assert!(neutral.iter().all(|v| v[0] == 1.));
    let mut opposite = f;
    opposite.settings.to_light = [0., -0.6, 0.8];
    let (neutral, _, counts) = source.trace(opposite);
    assert_eq!(counts[0], 0);
    assert!(neutral.iter().all(|v| v[0] == 1.));
    let src = [1., 2., 3., 0.5];
    let direct = [0.25, 1., 2., 0.];
    let receiver = [1., 0., 1., 0.];
    let shade = [0.5, 0.5, 1., 0.];
    assert_eq!(
        contact::composite(src, direct, receiver, shade),
        [0.875, 1.5, 2., 0.5]
    );
    assert_eq!(
        contact::composite(src, [2., 1., 2., 0.], receiver, shade),
        src.map(f64::from)
    );
    assert_eq!(
        contact::composite(src, direct, receiver, [1., 0., 0., 0.]),
        src.map(f64::from)
    );
}

#[test]
fn same_caster_refines_actual_metric_contact_band() {
    let mut f = frame(1, [0.; 3], Quality::High);
    f.geometry.extent = [8, 3];
    f.settings.to_light = [0.6, 0., -0.8];
    let p = f.geometry.projection;
    let depth = |z: f32| {
        ((f64::from(p.far) / (f64::from(p.far) - f64::from(p.near)))
            * (1. - f64::from(p.near) / f64::from(z))) as f32
    };
    let mut depths = [depth(6.); 24];
    depths[12] = depth(5.);
    let n = [[0., 0., -1., 1.]; 24];
    let mut m = [[1., 0., 1., 0.]; 24];
    m[12] = [0., 1., 1., 0.];
    let d = [[0.5, 0.5, 0.5, 0.]; 24];
    let base = [[1., 1., 1., 1.]; 24];
    let s = Surface {
        depth: &depths,
        normals: &n,
        masks: &m,
        direct: &d,
        base: &base,
    };
    let out = contact::trace(f, [3, 1], s).unwrap();
    assert_eq!(out.hit[..2], [4., 1.]);
    assert!(out.shade[0] < 1. && out.diagnostic[1] >= 4., "{out:?}");
    let malformed_direct = [[f32::from_bits(1), 0.5, 0.5, 0.]; 24];
    let split = [[0., 1., 1., 1.]; 24];
    let invalid = contact::trace(
        f,
        [3, 1],
        Surface {
            direct: &malformed_direct,
            base: &split,
            ..s
        },
    )
    .unwrap();
    assert_eq!(invalid.shade, [1., 0., 0., 0.]);
    assert_eq!(invalid.hit, [0.; 4]);
}
#[test]
fn separate_receiver_blocker_motion_same_mask_clamp_and_no_new_lit_history() {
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
    let w = active(f, Some(p), inputs(f));
    let depth = [0.75; 24];
    let normals = [[0., 0., -1., 1.]; 24];
    let mask = [[1., 1., 1., 0.]; 24];
    let direct = [[0.5, 0.5, 0.5, 0.]; 24];
    let base = [[1., 1., 1., 1.]; 24];
    let surface = Surface {
        depth: &depth,
        normals: &normals,
        masks: &mask,
        direct: &direct,
        base: &base,
    };
    let z = ao::reconstruct(p.geometry.projection, [8, 3], [4, 1], 0.75)
        .unwrap()
        .unwrap()[2] as f32;
    let hit = [4., 1., z, 1.];
    let fresh = [0.75, 0.5, 1., 0.];
    let mut shade = [fresh; 24];
    shade[10][0] = 0.5;
    let old = [0.625, 0.5, 1., 0.];
    let mut motion = [[0., 0., 1., 4.]; 24];
    let run = |m: &[[f32; 4]; 24],
               prior: [f32; 4],
               ph: [f32; 4],
               src: Surface<'_>,
               hits: &[[f32; 4]; 24]| {
        contact::resolve(
            w,
            [3, 1],
            Layers {
                shade: &shade,
                hit: hits,
                surface: src,
            },
            Some(m),
            Some(Layers {
                shade: &[prior; 24],
                hit: &[ph; 24],
                surface,
            }),
        )
        .unwrap()
    };
    let positive = run(&motion, old, hit, surface, &[hit; 24]);
    assert_eq!(positive.shade, [0.671875, 0.5, 1., 0.]);
    assert_eq!(positive.diagnostic, [0.625, 3., 1., 4.]);
    motion[11][0] = 0.015625;
    assert_eq!(run(&motion, old, hit, surface, &[hit; 24]), positive);
    motion[11][0] = 0.0157;
    assert_eq!(
        run(&motion, old, hit, surface, &[hit; 24]).diagnostic[3],
        1.
    );
    motion[11] = [0., 0., 1., 4.];
    motion[12] = [0., 0., 0., 3.];
    assert_eq!(
        run(&motion, old, hit, surface, &[hit; 24]).diagnostic[3],
        2.
    );
    motion[12] = [0., 0., 1., 4.];
    assert_eq!(
        run(&motion, old, [5., 1., z, 1.], surface, &[hit; 24]).diagnostic[3],
        3.
    );
    let mut hits = [hit; 24];
    hits[10] = [5., 1., z, 1.];
    let mut other = mask;
    other[13] = [0., 1., 1., 0.];
    let clamped = run(
        &motion,
        old,
        hit,
        Surface {
            masks: &other,
            ..surface
        },
        &hits,
    );
    assert_eq!(clamped.shade, fresh.map(f64::from));
    assert_eq!(clamped.diagnostic, positive.diagnostic);
    for tiny in [1u32, 0x80000001u32] {
        let mut bad_neighbor = mask;
        bad_neighbor[10][3] = f32::from_bits(tiny);
        let x = run(
            &motion,
            old,
            hit,
            Surface {
                masks: &bad_neighbor,
                ..surface
            },
            &[hit; 24],
        );
        assert_eq!(x, clamped);
    }
    hits[11] = [3., 1., z, 1.];
    assert_eq!(
        run(&motion, old, hit, surface, &hits).shade,
        [1., 0., 0., 0.]
    );
    let mut lit = shade;
    lit[11] = [1., 0., 0., 0.];
    let now = contact::resolve(
        w,
        [3, 1],
        Layers {
            shade: &lit,
            hit: &[hit; 24],
            surface,
        },
        Some(&motion),
        Some(Layers {
            shade: &[old; 24],
            hit: &[hit; 24],
            surface,
        }),
    )
    .unwrap();
    assert_eq!(now.shade, [1., 0., 0., 0.]);
    assert_eq!(now.diagnostic, [0., -1., -1., 0.]);
    let split = [0., 1., 1., 0.5];
    assert_eq!(
        contact::composite(
            split,
            [f32::from_bits(1), 0.5, 0.5, 0.],
            mask[0],
            [0.5, 0.5, 1., 0.]
        ),
        split.map(f64::from)
    );
    let bytes = w.resolve_constants();
    assert_eq!(&bytes[28..32], &contact::HISTORY_WEIGHT.to_le_bytes());
    assert_eq!(&bytes[44..48], &[0; 4]);
    let raw = [-0.0, f32::from_bits(1), 0.5, -0.0f32];
    assert_eq!(
        contact::composite(raw, [0., 0., 0.25, 0.], mask[0], [0.5, 0.5, 1., 0.])
            .map(|v| (v as f32).to_bits()),
        [-0.0, f32::from_bits(1), 0.375, -0.0f32].map(f32::to_bits)
    );
}
