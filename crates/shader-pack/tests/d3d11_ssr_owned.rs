//! Genuine SDK FXC / D3D11 WARP SSR developer fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "ssr_support/lab.rs"]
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
    ssr::{self, Frame, History, Layers, Quality, Settings, Surface},
    verify_ssr_owned_bundle, verify_surface_motion_bundle,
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
            .args(["build-ssr-owned-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "SSR developer FXC build",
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
            .expect("unexpected actual SSR binding");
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
            distance_m: 8.,
            thickness_m: 0.25,
            strength: 1.,
            quality,
        },
    }
}
struct Prior {
    observed: Observed,
    scene: producer::Observed,
}
fn surface<'a>(obs: &'a producer::Observed, layer: &'a Observed) -> Surface<'a> {
    Surface {
        depth: &obs.depth,
        normals: &obs.normal,
        materials: &layer.material,
        base: &obs.original,
    }
}
#[derive(Default)]
struct Counts {
    pixels: usize,
    hits: usize,
    miss: usize,
    admitted: usize,
    rejected: usize,
    shifted: usize,
}
fn validate(
    w: ssr::Work,
    obs: &Observed,
    src: &producer::Observed,
    previous: Option<&Prior>,
) -> R<Counts> {
    let f = w.current();
    let e = f.geometry.extent;
    let n = e[0] as usize * e[1] as usize;
    if [
        obs.material.len(),
        obs.fresh.len(),
        obs.hit.len(),
        obs.resolved.len(),
        obs.diagnostic.len(),
        obs.composite.len(),
        src.ambient.len(), // shared actual producer verifies the separate upstream chart; SSR never samples it
    ]
    .into_iter()
    .any(|a| a != n)
        || obs.material != lab::material_chart(f)
    {
        return Err("actual SSR inventory/material mismatch".into());
    }
    let s = surface(src, obs);
    let l = Layers {
        reflection: &obs.fresh,
        hit: &obs.hit,
        surface: s,
    };
    let prior = previous.map(|p| Layers {
        reflection: &p.observed.resolved,
        hit: &p.observed.hit,
        surface: surface(&p.scene, &p.observed),
    });
    let mut c = Counts::default();
    for i in 0..n {
        let px = [i as u32 % e[0], i as u32 / e[0]];
        let r = ssr::trace(f, px, s).map_err(|why| format!("SSR independent trace {why:?}"))?;
        compare(
            obs.fresh[i],
            r.color,
            0.001,
            0.001,
            "actual metric reflection",
            i,
        )?;
        compare(obs.hit[i], r.hit, 0.0002, 0.0002, "actual refined hit", i)?;
        if obs.hit[i][..2] != [r.hit[0] as f32, r.hit[1] as f32] || obs.hit[i][3] != r.hit[3] as f32
        {
            return Err("actual SSR discrete hit/valid disagreement".into());
        }
        if obs.hit[i][3] == 1. {
            c.hits += 1;
            let hit = obs.hit[i];
            let j = hit[1] as usize * e[0] as usize + hit[0] as usize;
            if src.truth[i].kind != scene::Kind::Floor
                || src.truth[j].kind == scene::Kind::Sky
                || obs.fresh[i][..3] != src.original[j][..3]
            {
                return Err("SSR invented reflection from an unqualified texel".into());
            }
        } else {
            c.miss += 1;
            if obs.fresh[i] != [0.; 4]
                || obs.resolved[i] != [0.; 4]
                || obs.composite[i] != src.original[i]
            {
                return Err("SSR miss did not preserve original".into());
            }
        }
        let result = ssr::resolve(w, px, l, w.prior().map(|_| src.motion.as_slice()), prior)
            .map_err(|why| format!("SSR f64 history {why:?}"))?;
        compare(
            obs.resolved[i],
            result.color,
            0.0003,
            0.0002,
            "SSR actual resolved",
            i,
        )?;
        if obs.diagnostic[i] != result.diagnostic.map(|x| x as f32) {
            return Err(format!(
                "SSR actual temporal decision at {px:?}: {:?} != {:?}",
                obs.diagnostic[i], result.diagnostic
            )
            .into());
        }
        if obs.hit[i][3] == 1. && w.prior().is_some() {
            if obs.diagnostic[i][3] == 4. {
                c.admitted += 1;
                if obs.diagnostic[i][1..3] != [px[0] as f32, px[1] as f32] {
                    c.shifted += 1;
                }
            } else {
                c.rejected += 1;
                if obs.resolved[i] != obs.fresh[i] {
                    return Err("SSR rejected prior changed fresh".into());
                }
            }
        }
        let color = ssr::composite(src.original[i], obs.material[i], obs.resolved[i]);
        compare(
            obs.composite[i],
            color,
            0.0003,
            0.0002,
            "SSR real composite",
            i,
        )?;
        if obs.composite[i][3].to_bits() != src.original[i][3].to_bits() {
            return Err("SSR changed straight alpha".into());
        }
        c.pixels += 1;
    }
    Ok(c)
}

fn profile_matrix(
    pack: &gge_shader_pack::SsrOwnedPack,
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
        LabEffect::Ssr,
        3,
        manifest,
        &[&pack.trace, &pack.temporal, &pack.composite],
    )?;
    for profile in Profile::ALL {
        let mut run = Run::new(profile, LabEffect::Ssr)?;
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
            f.settings.strength = plan.primary.unwrap();
            producer.draw(f.geometry)?;
            let loan = producer.loan()?;
            let src = producer.observe()?;
            let before = lab.count();
            let receipt = lab.render(true, f, &loan, true)?;
            let w = receipt
                .work
                .ok_or("active profile SSR unexpectedly bypassed")?;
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
            if seq == 4 && !(counts.hits > 0 && counts.admitted > 0 && counts.shifted > 0) {
                return Err("actual profile moving witness absent".into());
            }
            let mut inputs = Inputs::from_geometry(f.geometry, &src)?;
            inputs.rgba("material", &obs.material)?;
            let wire = w
                .current()
                .trace_constants()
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
    bundle: &gge_shader_pack::SsrOwnedPack,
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
        return Err("cold SSR bypass allocated or changed original".into());
    }
    let mut prior = None;
    let mut previous_receipt = None;
    let mut totals = Counts::default();
    for (seq, x, cut, motion, reason) in [
        (2, 0., false, true, History::NoPrior),
        (3, 0., false, true, History::Reproject),
        (4, 0.15, false, true, History::Reproject),
        (5, 0.2, true, true, History::Cut),
        (6, 0.2, false, false, History::Motion),
        (8, 0.25, false, true, History::Sequence),
    ] {
        let f = frame(seq, 1, e, [x, 0., 0.], q, cut);
        producer.draw(f.geometry)?;
        let loan = producer.loan()?;
        let source = producer.observe()?;
        let receipt = lab.render(true, f, &loan, motion)?;
        let w = receipt.work.ok_or("active SSR did not produce work")?;
        if w.history() != reason {
            return Err(format!("SSR history {:?} != {reason:?}", w.history()).into());
        }
        let obs = lab.observe(&receipt)?;
        let counts = validate(w, &obs, &source, w.prior().and(prior.as_ref()))?;
        if let Some(old) = previous_receipt.as_ref()
            && lab.observe(old).is_ok()
        {
            return Err("old SSR receipt observed new scratch".into());
        }
        if seq == 3 {
            let p = prior.as_ref().ok_or("no stationary SSR")?;
            if obs.fresh != p.observed.fresh
                || obs.hit != p.observed.hit
                || obs.resolved != p.observed.resolved
            {
                return Err("stationary SSR flickered".into());
            }
            let before = lab.count();
            if lab.render(true, f, &loan, true).is_ok()
                || lab.count() != before
                || lab.observe(&receipt)? != obs
            {
                return Err("stale SSR attempt changed scratch".into());
            }
        }
        if seq == 4
            && (counts.hits == 0
                || counts.miss == 0
                || counts.admitted == 0
                || counts.rejected == 0
                || counts.shifted == 0)
        {
            return Err(format!("SSR actual moving witnesses missing hits={} miss={} admitted={} rejected={} shifted={}",counts.hits,counts.miss,counts.admitted,counts.rejected,counts.shifted).into());
        }
        if seq == 4 && visual_evidence::enabled() {
            let first = w
                .current()
                .trace_constants()
                .map_err(|e| format!("visual exact current constants: {e:?}"))?;
            let temporal = w.resolve_constants();
            visual_evidence::capture(
                &g,
                Capture {
                    case: Case {
                        effect: Effect::Ssr,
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
                    programs: &[&bundle.trace, &bundle.temporal, &bundle.composite],
                    wires: &[
                        Wire {
                            program: "ssr_trace_cs",
                            slot: 0,
                            bytes: &first,
                        },
                        Wire {
                            program: "ssr_temporal_cs",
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
        totals.pixels += counts.pixels;
        totals.hits += counts.hits;
        totals.miss += counts.miss;
        totals.admitted += counts.admitted;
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
    for (seq, enabled, strength, invalid) in [
        (9, false, 1., false),
        (10, true, 0., false),
        (11, true, 1., true),
    ] {
        let mut f = frame(seq, 1, e, [0.25, 0., 0.], q, false);
        f.settings.strength = strength;
        if invalid {
            f.settings.distance_m = f32::NAN;
        }
        producer.draw(f.geometry)?;
        let source = producer.loan()?;
        let before = g.floats(&source.current().original)?;
        let r = lab.render(enabled, f, &source, true);
        if invalid {
            if r.is_ok() {
                return Err("invalid SSR settings admitted".into());
            }
        } else {
            let r = r?;
            if r.work.is_some()
                || gpu::id(&r.texture)? != gpu::id(&source.current().original.tex)?
                || g.floats(&source.current().original)? != before
            {
                return Err("SSR bypass source mismatch".into());
            }
        }
        if lab.count() != count
            || !lab.sentinel_retained()?
            || lab.observe(previous_receipt.as_ref().unwrap()).is_ok()
        {
            return Err("SSR bypass/invalid changed retained scratch or labeled old result".into());
        }
    }
    let f = frame(12, 1, e, [0.25, 0., 0.], q, false);
    producer.draw(f.geometry)?;
    let r = lab.render(true, f, &producer.loan()?, true)?;
    if r.work.is_none_or(|w| w.prior().is_some()) {
        return Err("SSR invalid frame retained history".into());
    }
    let f = frame(13, 2, [33, 25], [0.25, 0., 0.], q, false);
    producer.draw(f.geometry)?;
    let now = lab.render(true, f, &producer.loan()?, true)?;
    let w = now.work.ok_or("SSR resize")?;
    if w.history() != History::Generation
        || w.prior().is_some()
        || gpu::id(&now.texture)? == gpu::id(&r.texture)?
        || lab.observe(&r).is_ok()
    {
        return Err("SSR resize retained previous resource/history".into());
    }
    validate(w, &lab.observe(&now)?, &producer.observe()?, None)?;
    lab.defence(f)?;
    g.device_ok()?;
    writeln!(
        std::io::stdout().lock(),
        "PASS owned SSR driver=warp adapter={:?} feature_level={:#x} quality={q:?} coarse_steps={} refinement=5 verified_pixels={} actual_hits={} misses={} prior_admitted={} prior_rejected={} shifted={} off_original=true native_gpu_timing=not_measured GTA=unverified dispatches={}",
        g.adapter,
        g.level,
        q.steps(),
        totals.pixels,
        totals.hits,
        totals.miss,
        totals.admitted,
        totals.rejected,
        totals.shifted,
        lab.count()
    )?;
    Ok(())
}
fn foreign_native_predecessor(
    bundle: &gge_shader_pack::SsrOwnedPack,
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
        return Err("SSR native foreign producer test lacks distinct actual identities".into());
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
    let w = curr.work.ok_or("SSR foreign frame should render freshly")?;
    let obs = lab.observe(&curr)?;
    if w.history() != History::Motion
        || w.prior().is_some()
        || obs.resolved != obs.fresh
        || lab.observe(&old).is_ok()
    {
        return Err("SSR reused foreign predecessor or old receipt".into());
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
        || !lab.observe(&curr)?.diagnostic.iter().any(|d| d[3] == 4.)
    {
        return Err("SSR exact own native predecessor failed re-admission".into());
    }
    writeln!(
        std::io::stdout().lock(),
        "PASS SSR native predecessor same_stamp_foreign=fresh exact_own=reproject stale_receipt=refused"
    )?;
    Ok(())
}
#[test]
fn actual_ssr_fxcs_reflection_and_owned_d32_motion_warp_all_quality() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    let hierarchy = scratch.path().join("shared-depth");
    let built = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["build-depth-hierarchy-owned-lab", "--fxc"])
            .arg(&compiler)
            .arg("--shaders")
            .arg(root.join("common"))
            .arg("--out")
            .arg(&hierarchy),
        "shared depth developer SDK FXC build",
    );
    assert!(
        built.status.success(),
        "{} {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let hierarchy = gge_shader_pack::verify_depth_hierarchy_bundle(&hierarchy).unwrap();
    reflect(
        &hierarchy.seed,
        Some((
            "DepthHierarchy",
            &[("Projection", D3D_SVT_FLOAT), ("SourceLevel", D3D_SVT_UINT)],
        )),
        &["DeviceDepth"],
        &["MetricRange"],
    );
    reflect(
        &hierarchy.reduce,
        Some((
            "DepthHierarchy",
            &[("Reserved", D3D_SVT_FLOAT), ("SourceLevel", D3D_SVT_UINT)],
        )),
        &["PreviousRange"],
        &["MetricRange"],
    );
    let reduced_dir = scratch.path().join("ao-reduced");
    let built = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["build-ao-reduced-owned-lab", "--fxc"])
            .arg(&compiler)
            .arg("--shaders")
            .arg(root.join("ao"))
            .arg("--out")
            .arg(&reduced_dir),
        "reduced AO developer SDK FXC build",
    );
    assert!(
        built.status.success(),
        "{} {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let reduced = gge_shader_pack::verify_ao_reduced_bundle(&reduced_dir).unwrap();
    let fields = [
        ("Projection", D3D_SVT_FLOAT),
        ("Metric", D3D_SVT_FLOAT),
        ("ExtentKernel", D3D_SVT_UINT),
    ];
    reflect(
        &reduced.gather,
        Some(("AoReducedFrame", &fields)),
        &["DeviceDepth", "WorldNormal", "DepthRange"],
        &["ReducedAo"],
    );
    reflect(
        &reduced.upsample,
        Some(("AoReducedFrame", &fields)),
        &["DeviceDepth", "WorldNormal", "DepthRange", "ReducedAo"],
        &["FreshAo", "ViewPosition"],
    );
    let hiz = scratch.path().join("hierarchical-ssr");
    let built = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["build-ssr-hierarchy-owned-lab", "--fxc"])
            .arg(&compiler)
            .arg("--shaders")
            .arg(root.join("ssr"))
            .arg("--out")
            .arg(&hiz),
        "hierarchical SSR developer SDK FXC build",
    );
    assert!(
        built.status.success(),
        "{} {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let hiz = gge_shader_pack::verify_ssr_hierarchy_bundle(&hiz).unwrap();
    reflect(
        &hiz,
        Some((
            "SsrFrame",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("Metric", D3D_SVT_FLOAT),
                ("ExtentSteps", D3D_SVT_UINT),
            ],
        )),
        &[
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "LinearBase",
            "Range2",
            "Range4",
            "Range8",
        ],
        &["FreshReflection", "CurrentHit", "TraceCounts"],
    );
    build(&a, &compiler, &root.join("ssr"));
    build(&b, &compiler, &root.join("ssr"));
    let p = verify_ssr_owned_bundle(&a).unwrap();
    let second = verify_ssr_owned_bundle(&b).unwrap();
    assert_eq!(p.trace, second.trace);
    assert_eq!(p.temporal, second.temporal);
    assert_eq!(p.composite, second.composite);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::AoOwnedLab).is_err());
    reflect(
        &p.trace,
        Some((
            "SsrFrame",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("Metric", D3D_SVT_FLOAT),
                ("ExtentSteps", D3D_SVT_UINT),
            ],
        )),
        &["DeviceDepth", "WorldNormal", "OwnedMaterial", "LinearBase"],
        &["FreshReflection", "CurrentHit"],
    );
    reflect(
        &p.temporal,
        Some((
            "SsrResolve",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("CurrentOriginWeight", D3D_SVT_FLOAT),
                ("PreviousOrigin", D3D_SVT_FLOAT),
                ("ExtentHistory", D3D_SVT_UINT),
            ],
        )),
        &[
            "FreshReflection",
            "CurrentHit",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentMaterial",
            "MotionStatus",
            "PreviousReflection",
            "PreviousHit",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousMaterial",
        ],
        &["ResolvedReflection", "Diagnostic"],
    );
    reflect(
        &p.composite,
        None,
        &["LinearBase", "OwnedMaterial", "ResolvedReflection"],
        &["Composite"],
    );
    let surface = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        exercise(&p, &surface, q, &a, &manifest).unwrap();
    }
    profile_matrix(&p, &surface, &manifest).unwrap();
    foreign_native_predecessor(&p, &surface).unwrap();
    let file = b.join(Layout::SsrOwnedLab.specs()[1].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_ssr_owned_bundle(&b).is_err());
    writeln!(
        std::io::stdout().lock(),
        "PASS actual SSR SDK FXC reflection 3 programs exact manifest_sha256={}",
        gge_shader_pack::sha256_hex(&manifest)
    )
    .unwrap();
}
