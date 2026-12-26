//! Genuine SDK FXC / D3D11 WARP owned diffuse and sky fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "gi_support/chart.rs"]
mod chart;
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "gi_support/lab.rs"]
mod lab;
#[path = "ao_support/producer.rs"]
mod producer;
#[path = "profile_lab_support/mod.rs"]
mod profile_lab;
#[allow(dead_code, reason = "reuse exact independent geometry helpers")]
#[path = "ao_support/scene.rs"]
mod scene;
#[path = "visual_evidence_support/mod.rs"]
mod visual_evidence;
use gge_shader_pack::{
    Layout, ao,
    diffuse::{self, Frame, Layers, Quality, Settings, Surface},
    ssr::History,
    verify_diffuse_owned_bundle, verify_surface_motion_bundle,
};
use gpu::{Gpu, R};
use lab::{Lab, Observed};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use visual_evidence::{Capture, Case, Effect, Quality as CaptureQuality, Wire};
use windows::{
    Win32::Graphics::{
        Direct3D::{Fxc::D3DReflect, *},
        Direct3D11::*,
    },
    core::Interface,
};
fn bounded(cmd: &mut Command, description: &str) -> Output {
    const LIMIT: u64 = 128 * 1024;
    fn read<R: Read + Send + 'static>(p: R) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            p.take(LIMIT + 1)
                .read_to_end(&mut b)
                .expect("owned child receipt");
            b
        })
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("actual owned FXC bundle builder");
    let out = read(child.stdout.take().unwrap());
    let err = read(child.stderr.take().unwrap());
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{description} exceeded 120s");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = out.join().unwrap();
    let stderr = err.join().unwrap();
    assert!(stdout.len() <= LIMIT as usize && stderr.len() <= LIMIT as usize);
    Output {
        status,
        stdout,
        stderr,
    }
}
fn fxc() -> PathBuf {
    if let Some(p) = env::var_os("GGE_FXC") {
        let p = PathBuf::from(p);
        assert!(p.is_absolute() && p.is_file());
        return p;
    }
    let root = PathBuf::from(env::var_os("ProgramFiles(x86)").expect("ProgramFiles(x86)"))
        .join("Windows Kits/10/bin");
    let mut found: Vec<_> = fs::read_dir(root)
        .expect("actual x64 SDK FXC required")
        .filter_map(|e| {
            let e = e.ok()?;
            let version: Vec<u32> = e
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let p = e.path().join("x64/fxc.exe");
            (version.len() == 4 && p.is_file()).then_some((version, p))
        })
        .collect();
    found.sort_unstable();
    found.pop().expect("x64 SDK FXC missing").1
}
fn build(out: &Path, fxc: &Path, source: &Path) {
    let r = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["build-diffuse-owned-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "diffuse developer FXC build",
    );
    assert!(
        r.status.success(),
        "{} {}",
        String::from_utf8_lossy(&r.stdout),
        String::from_utf8_lossy(&r.stderr)
    );
}
fn name(p: windows::core::PCSTR) -> String {
    assert!(!p.is_null()); // SAFETY: reflection-owned NUL string, parent live.
    unsafe { p.to_string().unwrap() }
}
fn reflect(
    bytes: &[u8],
    cb: Option<(&str, &[(&str, D3D_SHADER_VARIABLE_TYPE)])>,
    srvs: &[&str],
    uavs: &[&str],
) {
    let mut raw = std::ptr::null_mut(); // SAFETY: exact checked SDK DXBC and matching IID, native returned object.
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
    assert_eq!(desc.Version, 0x0005_0050);
    assert_eq!(desc.ConstantBuffers, u32::from(cb.is_some()));
    assert_eq!(
        desc.BoundResources,
        (srvs.len() + uavs.len() + usize::from(cb.is_some())) as u32
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!((x, y, z), (8, 8, 1));
    let mut expected = std::collections::BTreeMap::new();
    if let Some((cb_name, fields)) = cb {
        let cb = unsafe { r.GetConstantBufferByIndex(0).expect("actual b0") };
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut bd).unwrap();
        }
        assert_eq!(name(bd.Name), cb_name);
        assert_eq!(
            (bd.Size, bd.Variables),
            (fields.len() as u32 * 16, fields.len() as u32)
        );
        expected.insert(cb_name, (D3D_SIT_CBUFFER, 0));
        for (i, &(field, kind)) in fields.iter().enumerate() {
            let v = unsafe { cb.GetVariableByIndex(i as u32).unwrap() };
            let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
            unsafe {
                v.GetDesc(&mut vd).unwrap();
            }
            assert_eq!(
                (name(vd.Name), vd.StartOffset, vd.Size),
                (field.into(), i as u32 * 16, 16)
            );
            let ty = unsafe { v.GetType().unwrap() };
            let mut td = D3D11_SHADER_TYPE_DESC::default();
            unsafe {
                ty.GetDesc(&mut td).unwrap();
            }
            assert_eq!(
                (
                    td.Class,
                    td.Type,
                    td.Rows,
                    td.Columns,
                    td.Elements,
                    td.Members
                ),
                (D3D_SVC_VECTOR, kind, 1, 4, 0, 0)
            );
        }
    }
    for (i, &n) in srvs.iter().enumerate() {
        expected.insert(n, (D3D_SIT_TEXTURE, i as u32));
    }
    for (i, &n) in uavs.iter().enumerate() {
        expected.insert(n, (D3D_SIT_UAV_RWTYPED, i as u32));
    }
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        let n = name(b.Name);
        let (kind, slot) = expected
            .remove(n.as_str())
            .expect("unexpected actual diffuse binding");
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (kind, slot, 1));
        if kind != D3D_SIT_CBUFFER {
            assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
            assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        }
    }
    assert!(expected.is_empty());
}
fn compare(
    got: [f32; 4],
    want: [f64; 4],
    absolute: f64,
    relative: f64,
    label: &str,
    i: usize,
) -> R<()> {
    for (k, (&a, b)) in got.iter().zip(want).enumerate() {
        if !a.is_finite() || (f64::from(a) - b).abs() > absolute + relative * b.abs() {
            return Err(format!("{label} pixel {i} field {k}: {a} vs {b}").into());
        }
    }
    Ok(())
}
fn frame(
    seq: u64,
    generation: u64,
    e: [u32; 2],
    camera: [f32; 3],
    quality: Quality,
    cut: bool,
) -> Frame {
    Frame {
        geometry: scene::frame(
            seq,
            generation,
            e,
            camera,
            seq * 33_333_333,
            ao::Quality::Low,
            cut,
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
struct Prior {
    observed: Observed,
    scene: producer::Observed,
}
fn surface<'a>(obs: &'a producer::Observed, l: &'a Observed) -> Surface<'a> {
    Surface {
        depth: &obs.depth,
        normals: &obs.normal,
        direct: &l.direct,
        albedo: &l.albedo,
        sky: &l.sky,
        base: &obs.original,
    }
}
#[derive(Default)]
struct Counts {
    pixels: usize,
    bounce: usize,
    sky: usize,
    blocked: u64,
    admitted: [usize; 2],
    rejected: usize,
    shifted: usize,
}
fn validate(
    w: diffuse::Work,
    o: &Observed,
    src: &producer::Observed,
    previous: Option<&Prior>,
) -> R<Counts> {
    let f = w.current();
    let e = f.geometry.extent;
    let n = e[0] as usize * e[1] as usize;
    let (d, a, sky) = chart::chart(f);
    if [
        o.direct.len(),
        o.albedo.len(),
        o.sky.len(),
        o.fresh_bounce.len(),
        o.fresh_sky.len(),
        o.gather_diagnostic.len(),
        o.bounce.len(),
        o.skylight.len(),
        o.diagnostic.len(),
        o.composite.len(),
        src.ambient.len(),
    ]
    .into_iter()
    .any(|a| a != n)
        || o.direct != d
        || o.albedo != a
        || o.sky != sky
    {
        return Err("actual diffuse inventory/owned source chart mismatch".into());
    }
    let s = surface(src, o);
    let l = Layers {
        bounce: &o.fresh_bounce,
        sky: &o.fresh_sky,
        surface: s,
    };
    let prior = previous.map(|p| Layers {
        bounce: &p.observed.bounce,
        sky: &p.observed.skylight,
        surface: surface(&p.scene, &p.observed),
    });
    let mut c = Counts::default();
    let kernel = f.settings.quality.kernel();
    let bound = (kernel[0] * kernel[1]) as f32;
    for i in 0..n {
        let px = [i as u32 % e[0], i as u32 / e[0]];
        let r = diffuse::gather(f, px, s)
            .map_err(|why| format!("independent diffuse gather {why:?}"))?;
        compare(
            o.fresh_bounce[i],
            r.bounce,
            0.00015,
            0.0003,
            "actual diffuse bounce",
            i,
        )?;
        compare(
            o.fresh_sky[i],
            r.sky,
            0.00015,
            0.0003,
            "actual explicit sky",
            i,
        )?;
        let d = o.gather_diagnostic[i];
        if d != [r.bounce[3] as f32, r.sky[3] as f32, r.blocked as f32, 0.]
            || d[0] != o.fresh_bounce[i][3]
            || d[1] != o.fresh_sky[i][3]
            || d[0] + d[1] + d[2] > bound
        {
            return Err(format!(
                "actual diffuse discrete support/occlusion at {px:?}: {d:?} vs {r:?}"
            )
            .into());
        }
        c.blocked += d[2] as u64;
        if o.fresh_bounce[i][..3].iter().any(|&v| v > 0.) {
            c.bounce += 1;
        }
        if o.fresh_sky[i][..3].iter().any(|&v| v > 0.) {
            c.sky += 1;
        }
        if src.truth[i].kind == scene::Kind::Sky
            && (o.fresh_bounce[i] != [0.; 4]
                || o.fresh_sky[i] != [0.; 4]
                || o.bounce[i] != [0.; 4]
                || o.skylight[i] != [0.; 4]
                || o.composite[i] != src.original[i])
        {
            return Err("diffuse invented receiver/lighting in sky".into());
        }
        let result = diffuse::resolve(w, px, l, w.prior().map(|_| src.motion.as_slice()), prior)
            .map_err(|why| format!("diffuse f64 history {why:?}"))?;
        compare(
            o.bounce[i],
            result.bounce,
            0.00015,
            0.0003,
            "actual resolved bounce",
            i,
        )?;
        compare(
            o.skylight[i],
            result.sky,
            0.00015,
            0.0003,
            "actual resolved sky",
            i,
        )?;
        if o.diagnostic[i] != result.diagnostic.map(|x| x as f32) {
            return Err(format!(
                "diffuse temporal decision at {px:?}: {:?} != {:?}",
                o.diagnostic[i], result.diagnostic
            )
            .into());
        }
        for (k, a) in c.admitted.iter_mut().enumerate() {
            if o.diagnostic[i][k + 2] == 4. {
                *a += 1;
            }
        }
        if o.diagnostic[i][2..]
            .iter()
            .any(|v| [1., 2., 3.].contains(v))
        {
            c.rejected += 1;
        }
        if o.diagnostic[i][2..].contains(&4.)
            && o.diagnostic[i][..2] != [px[0] as f32, px[1] as f32]
        {
            c.shifted += 1;
        }
        for (fresh, resolved) in [
            (o.fresh_bounce[i], o.bounce[i]),
            (o.fresh_sky[i], o.skylight[i]),
        ] {
            if fresh[..3] == [0.; 3] && resolved[..3] != [0.; 3] {
                return Err("diffuse unsupported current lane resurrected old light".into());
            }
        }
        let color = diffuse::composite(src.original[i], o.bounce[i], o.skylight[i]);
        compare(
            o.composite[i],
            color,
            0.0003,
            0.0002,
            "actual owned diffuse composition",
            i,
        )?;
        if o.composite[i][3].to_bits() != src.original[i][3].to_bits()
            || (o.bounce[i][..3] == [0.; 3]
                && o.skylight[i][..3] == [0.; 3]
                && o.composite[i] != src.original[i])
        {
            return Err("diffuse changed alpha or exact no-addition fallback".into());
        }
        c.pixels += 1;
    }
    Ok(c)
}

fn profile_matrix(
    pack: &gge_shader_pack::DiffuseOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    manifest: &[u8],
) -> R<()> {
    use profile_lab::{
        native::{Inputs, Matrix, Run, Sample},
        policy::{Effect as LabEffect, Profile, Tier},
    };
    let g = Gpu::warp()?;
    let mut matrix = Matrix::new(
        &g,
        LabEffect::Diffuse,
        3,
        manifest,
        &[&pack.gather, &pack.temporal, &pack.composite],
    )?;
    for profile in Profile::ALL {
        let mut run = Run::new(profile, LabEffect::Diffuse)?;
        let plan = run.plan();
        let q = match plan.tier {
            Tier::Low => Quality::Low,
            Tier::Balanced => Quality::Balanced,
            Tier::High => Quality::High,
            Tier::Fixed => return Err("unexpected fixed profile".into()),
        };
        let mut producer = producer::Producer::new(&g, surface)?;
        let mut lab = Lab::new(&g, pack);
        let e = scene::EXTENT;
        let initial = frame(1, 1, e, [0.; 3], q, false);
        producer.draw(initial.geometry)?;
        let off = lab.render(false, initial, &producer.loan()?, true)?;
        assert!(off.work.is_none());
        let mut previous: Option<Prior> = None;
        for (seq, x) in [(2, 0.), (3, 0.), (4, 0.15)] {
            let mut f = frame(seq, 1, e, [x, 0., 0.], q, false);
            f.settings.bounce = plan.primary.unwrap();
            f.settings.sky = plan.secondary.unwrap();
            producer.draw(f.geometry)?;
            let loan = producer.loan()?;
            let src = producer.observe()?;
            let before = lab.count();
            let receipt = lab.render(true, f, &loan, true)?;
            let w = receipt
                .work
                .ok_or("active profile diffuse unexpectedly bypassed")?;
            let obs = lab.observe(&receipt)?;
            let expected = if seq == 2 {
                History::NoPrior
            } else {
                History::Reproject
            };
            if w.history() != expected {
                return Err("actual profile temporal history mismatch".into());
            }
            let counts = validate(w, &obs, &src, w.prior().and(previous.as_ref()))?;
            if seq == 4 && !(counts.bounce > 0 && counts.sky > 0 && counts.shifted > 0) {
                return Err("actual profile moving witness absent".into());
            }
            let mut inputs = Inputs::from_geometry(f.geometry, &src)?;
            inputs.rgba("direct", &obs.direct)?;
            inputs.rgba("albedo", &obs.albedo)?;
            inputs.rgba("sky", &obs.sky)?;
            let wire = w
                .current()
                .gather_constants()
                .map_err(|why| format!("profile current wire {why:?}"))?;
            let resolve = w.resolve_constants();
            run.record(Sample {
                source: inputs,
                original: &src.original,
                output: &obs.composite,
                wire: &wire,
                extra_wire: Some(&resolve),
                dispatches: lab.count() - before,
            })?;
            previous = Some(Prior {
                observed: obs,
                scene: src,
            });
        }
        matrix.add(run)?;
    }
    matrix.finish(&g)
}
fn exercise(
    bundle: &gge_shader_pack::DiffuseOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    q: Quality,
    bundle_dir: &Path,
    manifest: &[u8],
) -> R<()> {
    let g = Gpu::warp()?;
    let mut producer = producer::Producer::new(&g, surface)?;
    let mut lab = Lab::new(&g, bundle);
    let e = scene::EXTENT;
    let f = frame(1, 1, e, [0.; 3], q, false);
    producer.draw(f.geometry)?;
    let loan = producer.loan()?;
    let upstream = producer.observe()?;
    let off = lab.render(false, f, &loan, true)?;
    if off.work.is_some()
        || lab.allocated()
        || lab.count() != 0
        || gpu::id(&off.texture)? != gpu::id(&loan.current().original.tex)?
        || g.floats(&loan.current().original)? != upstream.original
    {
        return Err("cold diffuse bypass allocated/changed source".into());
    }
    // A separate cold Lab proves positive subnormal settings are canonical Off
    // before optional resources/dispatch. The smallest positive normal is active.
    let mut boundary_lab = Lab::new(&g, bundle);
    let mut sub = f;
    sub.settings.bounce = f32::from_bits(1);
    sub.settings.sky = f32::from_bits(0x007fffff);
    let r = boundary_lab.render(true, sub, &loan, true)?;
    if r.work.is_some()
        || boundary_lab.allocated()
        || boundary_lab.count() != 0
        || gpu::id(&r.texture)? != gpu::id(&loan.current().original.tex)?
        || g.floats(&loan.current().original)? != upstream.original
    {
        return Err("native positive-subnormal diffuse scheduled optional work".into());
    }
    let mut min = frame(2, 1, e, [0.; 3], q, false);
    min.settings.bounce = f32::MIN_POSITIVE;
    min.settings.sky = 0.;
    let mut probe_producer = producer::Producer::new(&g, surface)?;
    probe_producer.draw(min.geometry)?;
    let min_receipt = boundary_lab.render(true, min, &probe_producer.loan()?, true)?;
    let min_obs = boundary_lab.observe(&min_receipt)?;
    if !boundary_lab.allocated()
        || boundary_lab.count() != 3
        || !min_obs.fresh_bounce.iter().any(|v| v[3] > 0.)
        || min_obs.fresh_sky.iter().any(|&v| v != [0.; 4])
    {
        return Err(
            "minimum normal diffuse lane did not keep actual native bounded support".into(),
        );
    }
    let mut prior = None;
    let mut previous_receipt = None;
    let mut totals = Counts::default();
    let mut pair = None;
    for (seq, x, cut, motion, bounce, sky, reason) in [
        (2, 0., false, true, 1., 1., History::NoPrior),
        (3, 0., false, true, 1., 1., History::Reproject),
        (4, 0.15, false, true, 1., 1., History::Reproject),
        (5, 0.15, false, true, 1., 0., History::Settings),
        (6, 0.15, false, true, 0., 1., History::Settings),
        (7, 0.15, false, true, 1., 1., History::Settings),
        (8, 0.2, true, true, 1., 1., History::Cut),
        (9, 0.2, false, false, 1., 1., History::Motion),
        (11, 0.25, false, true, 1., 1., History::Sequence),
    ] {
        let mut f = frame(seq, 1, e, [x, 0., 0.], q, cut);
        f.settings.bounce = bounce;
        f.settings.sky = sky;
        producer.draw(f.geometry)?;
        let loan = producer.loan()?;
        let source = producer.observe()?;
        let receipt = lab.render(true, f, &loan, motion)?;
        let w = receipt.work.ok_or("active diffuse did not produce work")?;
        if w.history() != reason {
            return Err(format!("diffuse history {:?} != {reason:?}", w.history()).into());
        }
        let obs = lab.observe(&receipt)?;
        let counts = validate(w, &obs, &source, w.prior().and(prior.as_ref()))?;
        if let Some(old) = previous_receipt.as_ref()
            && lab.observe(old).is_ok()
        {
            return Err("old diffuse receipt observed new scratch".into());
        }
        if seq == 3 {
            let p = prior.as_ref().ok_or("no stationary diffuse")?;
            if obs.fresh_bounce != p.observed.fresh_bounce
                || obs.fresh_sky != p.observed.fresh_sky
                || obs.bounce != p.observed.bounce
                || obs.skylight != p.observed.skylight
            {
                return Err("stationary diffuse flickered".into());
            }
            let before = lab.count();
            if lab.render(true, f, &loan, true).is_ok()
                || lab.count() != before
                || lab.observe(&receipt)? != obs
            {
                return Err("stale diffuse changed scratch".into());
            }
        }
        if seq == 4 {
            if counts.bounce == 0
                || counts.sky == 0
                || counts.blocked == 0
                || counts.admitted.into_iter().any(|v| v == 0)
                || counts.rejected == 0
                || counts.shifted == 0
            {
                return Err(format!("missing actual diffuse witnesses bounce={} sky={} blocked={} admitted={:?} rejected={} shifted={}",counts.bounce,counts.sky,counts.blocked,counts.admitted,counts.rejected,counts.shifted).into());
            }
            if visual_evidence::enabled() {
                let first = w
                    .current()
                    .gather_constants()
                    .map_err(|e| format!("visual exact current constants: {e:?}"))?;
                let temporal = w.resolve_constants();
                visual_evidence::capture(
                    &g,
                    Capture {
                        case: Case {
                            effect: Effect::Diffuse,
                            quality: match q {
                                Quality::Low => CaptureQuality::Low,
                                Quality::Balanced => CaptureQuality::Balanced,
                                Quality::High => CaptureQuality::High,
                            },
                        },
                        geometry: w.current().geometry,
                        prior: w.prior().map(|p| p.geometry),
                        seed: None,
                        bundle_dir,
                        manifest,
                        programs: &[&bundle.gather, &bundle.temporal, &bundle.composite],
                        wires: &[
                            Wire {
                                program: "diffuse_gather_cs",
                                slot: 0,
                                bytes: &first,
                            },
                            Wire {
                                program: "diffuse_temporal_cs",
                                slot: 0,
                                bytes: &temporal,
                            },
                        ],
                        original: &loan.current().original.tex,
                        output: &receipt.texture,
                        verified_before: &source.original,
                        verified_after: &obs.composite,
                    },
                )?;
            }
            pair = Some((obs.fresh_bounce.clone(), obs.fresh_sky.clone()));
        }
        if seq == 5 || seq == 6 {
            let (pb, ps) = pair.as_ref().ok_or("no actual paired dual-lane scene")?;
            if seq == 5
                && (obs.fresh_bounce != *pb
                    || obs
                        .fresh_sky
                        .iter()
                        .chain(&obs.skylight)
                        .any(|&v| v != [0.; 4]))
                || seq == 6
                    && (obs.fresh_sky != *ps
                        || obs
                            .fresh_bounce
                            .iter()
                            .chain(&obs.bounce)
                            .any(|&v| v != [0.; 4]))
            {
                return Err(
                    "independent G03/G04 strength changed other lane or retained disabled lane"
                        .into(),
                );
            }
        }
        totals.pixels += counts.pixels;
        totals.bounce += counts.bounce;
        totals.sky += counts.sky;
        totals.blocked += counts.blocked;
        for (k, a) in totals.admitted.iter_mut().enumerate() {
            *a += counts.admitted[k];
        }
        totals.rejected += counts.rejected;
        totals.shifted += counts.shifted;
        prior = Some(Prior {
            observed: obs,
            scene: source,
        });
        previous_receipt = Some(receipt);
    }
    let count = lab.count();
    lab.sentinel()?;
    for (seq, enabled, both_zero, invalid) in [
        (12, false, false, false),
        (13, true, true, false),
        (14, true, false, true),
    ] {
        let mut f = frame(seq, 1, e, [0.25, 0., 0.], q, false);
        if both_zero {
            f.settings.bounce = 0.;
            f.settings.sky = 0.;
        }
        if invalid {
            f.settings.radius_m = f32::NAN;
        }
        producer.draw(f.geometry)?;
        let loan = producer.loan()?;
        let actual = g.floats(&loan.current().original)?;
        let r = lab.render(enabled, f, &loan, true);
        if invalid {
            if r.is_ok() {
                return Err("invalid diffuse settings admitted".into());
            }
        } else {
            let r = r?;
            if r.work.is_some()
                || gpu::id(&r.texture)? != gpu::id(&loan.current().original.tex)?
                || g.floats(&loan.current().original)? != actual
            {
                return Err("diffuse bypass source mismatch".into());
            }
        }
        if lab.count() != count
            || !lab.sentinel_retained()?
            || lab.observe(previous_receipt.as_ref().unwrap()).is_ok()
        {
            return Err(
                "diffuse bypass/invalid changed retained scratch or labeled old result".into(),
            );
        }
    }
    let f = frame(15, 1, e, [0.25, 0., 0.], q, false);
    producer.draw(f.geometry)?;
    let r = lab.render(true, f, &producer.loan()?, true)?;
    if r.work.is_none_or(|w| w.prior().is_some()) {
        return Err("diffuse malformed attempt retained history".into());
    }
    let f = frame(16, 2, [33, 25], [0.25, 0., 0.], q, false);
    producer.draw(f.geometry)?;
    let now = lab.render(true, f, &producer.loan()?, true)?;
    let w = now.work.ok_or("diffuse resize")?;
    if w.history() != History::Generation
        || w.prior().is_some()
        || gpu::id(&now.texture)? == gpu::id(&r.texture)?
        || lab.observe(&r).is_ok()
    {
        return Err("diffuse resize retained previous resource/history".into());
    }
    validate(w, &lab.observe(&now)?, &producer.observe()?, None)?;
    lab.positive_gather_defence(f, &producer.loan()?)?;
    lab.defence(f)?;
    g.device_ok()?;
    let k = q.kernel();
    writeln!(
        std::io::stdout().lock(),
        "PASS owned diffuse driver=warp adapter={:?} feature_level={:#x} quality={q:?} taps={} interior_probes=3 verified_pixels={} actual_bounce={} actual_sky={} actual_occlusion_blocked={} prior_admitted={:?} prior_rejected={} shifted={} independent_lanes=true off_original=true native_gpu_timing=not_measured GTA=unverified dispatches={}",
        g.adapter,
        g.level,
        k[0] * k[1],
        totals.pixels,
        totals.bounce,
        totals.sky,
        totals.blocked,
        totals.admitted,
        totals.rejected,
        totals.shifted,
        lab.count()
    )?;
    Ok(())
}
fn foreign_native_predecessor(
    bundle: &gge_shader_pack::DiffuseOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
) -> R<()> {
    let g = Gpu::warp()?;
    let mut a = producer::Producer::new(&g, surface)?;
    let mut b = producer::Producer::new(&g, surface)?;
    let mut lab = Lab::new(&g, bundle);
    let f = frame(1, 1, scene::EXTENT, [0.; 3], Quality::Balanced, false);
    a.draw(f.geometry)?;
    b.draw(f.geometry)?;
    let ax = a.loan()?;
    let bx = b.loan()?;
    if ax.frame() != bx.frame()
        || gpu::id(&ax.current().depth.tex)? == gpu::id(&bx.current().depth.tex)?
        || gpu::id(&ax.current().normal.tex)? == gpu::id(&bx.current().normal.tex)?
    {
        return Err("diffuse native foreign producer test lacks distinct actual identities".into());
    }
    let old = lab.render(true, f, &ax, true)?;
    let f = frame(
        2,
        1,
        scene::EXTENT,
        [0.15, 0., 0.],
        Quality::Balanced,
        false,
    );
    b.draw(f.geometry)?;
    let curr = lab.render(true, f, &b.loan()?, true)?;
    let w = curr.work.ok_or("foreign valid frame should gather fresh")?;
    let obs = lab.observe(&curr)?;
    if w.history() != History::Motion
        || w.prior().is_some()
        || obs.bounce != obs.fresh_bounce
        || obs.skylight != obs.fresh_sky
        || lab.observe(&old).is_ok()
    {
        return Err("diffuse reused foreign prior or old receipt".into());
    }
    let f = frame(
        3,
        1,
        scene::EXTENT,
        [0.15, 0., 0.],
        Quality::Balanced,
        false,
    );
    b.draw(f.geometry)?;
    let curr = lab.render(true, f, &b.loan()?, true)?;
    if curr.work.is_none_or(|w| w.history() != History::Reproject)
        || !lab
            .observe(&curr)?
            .diagnostic
            .iter()
            .any(|d| d[2..].contains(&4.))
    {
        return Err("diffuse exact own predecessor failed re-admission".into());
    }
    writeln!(
        std::io::stdout().lock(),
        "PASS diffuse native predecessor same_stamp_foreign=fresh exact_own=reproject stale_receipt=refused"
    )?;
    Ok(())
}
#[test]
fn actual_diffuse_fxcs_reflection_and_owned_d32_motion_warp_all_quality() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    let hierarchy = scratch.path().join("hierarchical-diffuse");
    let built = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["build-diffuse-hierarchy-owned-lab", "--fxc"])
            .arg(&compiler)
            .arg("--shaders")
            .arg(root.join("gi"))
            .arg("--out")
            .arg(&hierarchy),
        "hierarchical diffuse developer SDK FXC build",
    );
    assert!(
        built.status.success(),
        "{} {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let hierarchy = gge_shader_pack::verify_diffuse_hierarchy_bundle(&hierarchy).unwrap();
    reflect(
        &hierarchy,
        Some((
            "DiffuseFrame",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("Settings", D3D_SVT_FLOAT),
                ("ExtentKernel", D3D_SVT_UINT),
            ],
        )),
        &[
            "DeviceDepth",
            "WorldNormal",
            "DirectRadiance",
            "DiffuseAlbedo",
            "ExplicitSky",
            "Range2",
            "Range4",
            "Range8",
        ],
        &[
            "FreshBounce",
            "FreshSky",
            "GatherDiagnostic",
            "VisibilityCounts",
        ],
    );
    build(&a, &compiler, &root.join("gi"));
    build(&b, &compiler, &root.join("gi"));
    let p = verify_diffuse_owned_bundle(&a).unwrap();
    let second = verify_diffuse_owned_bundle(&b).unwrap();
    assert_eq!(p.gather, second.gather);
    assert_eq!(p.temporal, second.temporal);
    assert_eq!(p.composite, second.composite);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::SsrOwnedLab).is_err());
    reflect(
        &p.gather,
        Some((
            "DiffuseFrame",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("Settings", D3D_SVT_FLOAT),
                ("ExtentKernel", D3D_SVT_UINT),
            ],
        )),
        &[
            "DeviceDepth",
            "WorldNormal",
            "DirectRadiance",
            "DiffuseAlbedo",
            "ExplicitSky",
        ],
        &["FreshBounce", "FreshSky", "GatherDiagnostic"],
    );
    reflect(
        &p.temporal,
        Some((
            "DiffuseResolve",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("CurrentOriginWeight", D3D_SVT_FLOAT),
                ("PreviousOrigin", D3D_SVT_FLOAT),
                ("ExtentHistory", D3D_SVT_UINT),
            ],
        )),
        &[
            "FreshBounce",
            "FreshSky",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentAlbedo",
            "MotionStatus",
            "PreviousBounce",
            "PreviousSky",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousAlbedo",
        ],
        &["ResolvedBounce", "ResolvedSky", "Diagnostic"],
    );
    reflect(
        &p.composite,
        None,
        &["LinearBase", "ResolvedBounce", "ResolvedSky"],
        &["Composite"],
    );
    let surface = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        exercise(&p, &surface, q, &a, &manifest).unwrap();
    }
    profile_matrix(&p, &surface, &manifest).unwrap();
    foreign_native_predecessor(&p, &surface).unwrap();
    let file = b.join(Layout::DiffuseOwnedLab.specs()[1].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_diffuse_owned_bundle(&b).is_err());
    writeln!(
        std::io::stdout().lock(),
        "PASS actual diffuse SDK FXC reflection 3 programs exact manifest_sha256={}",
        gge_shader_pack::sha256_hex(&manifest)
    )
    .unwrap();
}
