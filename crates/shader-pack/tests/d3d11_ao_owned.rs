//! Actual owned FXC/SM5 AO, genuine private WARP geometry D32/world normals/motion and per-pixel
//! independent oracle. No GTA buffers, release claim, GPU timing or physical performance evidence.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "ao_support/lab.rs"]
mod lab;
#[path = "ao_support/producer.rs"]
mod producer;
#[path = "profile_lab_support/mod.rs"]
mod profile_lab;
#[path = "ao_support/scene.rs"]
mod scene;
#[path = "visual_evidence_support/mod.rs"]
mod visual_evidence;
use gge_shader_pack::{
    Layout,
    ao::{self, Current, History, Previous, Quality, Surface, Work},
    verify_ao_owned_bundle, verify_surface_motion_bundle,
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
    build_layout(out, fxc, source, "build-ao-owned-lab");
}
fn build_layout(out: &Path, fxc: &Path, source: &Path, command: &str) {
    let r = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args([command, "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "AO developer FXC build",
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
            .expect("unexpected actual AO binding");
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (kind, slot, 1));
        if kind != D3D_SIT_CBUFFER {
            assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
            assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        }
    }
    assert!(expected.is_empty());
}
#[derive(Default)]
struct Counts {
    pixels: usize,
    contact: usize,
    far_neutral: usize,
    sky: usize,
    shifted: usize,
    changed: usize,
    rejected: usize,
}
struct Prior {
    observed: Observed,
    scene: producer::Observed,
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
fn validate(
    work: Work,
    obs: &Observed,
    scene: &producer::Observed,
    prior: Option<&Prior>,
) -> R<Counts> {
    let f = work.current();
    let e = f.extent;
    let n = (e[0] * e[1]) as usize;
    if [
        obs.fresh.len(),
        obs.points.len(),
        obs.resolved.len(),
        obs.diagnostic.len(),
        obs.composite.len(),
    ]
    .into_iter()
    .any(|a| a != n)
    {
        return Err("incomplete actual AO image".into());
    }
    let mut c = Counts::default();
    for (i, p) in scene.truth.iter().enumerate() {
        let px = [i as u32 % e[0], i as u32 / e[0]];
        let reference = ao::reference(
            f,
            px,
            Surface {
                depth: &scene.depth,
                normals: &scene.normal,
            },
        )
        .map_err(|why| format!("AO oracle {why:?}"))?;
        compare(
            obs.fresh[i],
            reference.ao(),
            0.0005,
            0.0003,
            "fresh metric AO",
            i,
        )?;
        if f64::from(obs.fresh[i][1]) != f64::from(reference.support)
            || obs.fresh[i][2] != if reference.valid { 1. } else { 0. }
        {
            return Err("AO discrete support or validity disagrees".into());
        }
        compare(
            obs.points[i],
            reference.point,
            0.0002,
            0.0002,
            "metric reconstruction",
            i,
        )?;
        let result = ao::resolve_reference(
            work,
            px,
            Current {
                ao: &obs.fresh,
                points: &obs.points,
                normals: &scene.normal,
                motion: work.previous().map(|_| scene.motion.as_slice()),
            },
            prior.map(|p| Previous {
                ao: &p.observed.resolved,
                surface: Surface {
                    depth: &p.scene.depth,
                    normals: &p.scene.normal,
                },
            }),
        )
        .map_err(|why| format!("AO temporal oracle {why:?}"))?;
        compare(obs.resolved[i], result.ao, 0.0005, 0.0003, "resolved AO", i)?;
        let expected = result
            .previous_pixel
            .map_or([0., -1., -1., f32::from(result.reason)], |p| {
                [ao::HISTORY_WEIGHT, p[0] as f32, p[1] as f32, 4.]
            });
        if obs.diagnostic[i] != expected {
            return Err(format!(
                "actual AO reprojection decision pixel{i}: {:?} vs {expected:?}",
                obs.diagnostic[i]
            )
            .into());
        }
        let color = ao::composite_reference(scene.original[i], scene.ambient[i], obs.resolved[i])
            .map_err(|e| format!("AO ambient oracle {e:?}"))?;
        compare(
            obs.composite[i],
            color,
            0.0003,
            0.0002,
            "actual AO ambient-only composition",
            i,
        )?;
        if obs.composite[i][3].to_bits() != scene.original[i][3].to_bits() {
            return Err("AO modified straight alpha".into());
        }
        if obs.resolved[i][0] == 1. && obs.composite[i] != scene.original[i] {
            return Err("neutral AO changed source".into());
        }
        if p.kind == scene::Kind::Sky {
            if obs.resolved[i] != [1., 0., 0., 0.] || obs.composite[i] != scene.original[i] {
                return Err("AO darkened sky".into());
            }
            c.sky += 1;
        }
        if obs.fresh[i][0] < 0.995 && (p.kind == scene::Kind::Wall || p.kind == scene::Kind::Floor)
        {
            c.contact += 1;
        }
        if scene::far_edge(&scene.truth, e, i) && obs.fresh[i][0] == 1. && obs.resolved[i][0] == 1.
        {
            c.far_neutral += 1;
        }
        if result.previous_pixel.is_some_and(|p| p != px) {
            c.shifted += 1;
        }
        if result.previous_pixel.is_some() && obs.resolved[i] != obs.fresh[i] {
            c.changed += 1;
        }
        if work.previous().is_some() && scene.motion[i][3] == 3. {
            if result.previous_pixel.is_some() {
                return Err("AO reused a disoccluded pixel".into());
            }
            c.rejected += 1;
        }
        c.pixels += 1;
    }
    Ok(c)
}

fn profile_matrix(
    pack: &gge_shader_pack::AoOwnedPack,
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
        LabEffect::Ao,
        3,
        manifest,
        &[&pack.reconstruct, &pack.temporal, &pack.composite],
    )?;
    for profile in Profile::ALL {
        let mut run = Run::new(profile, LabEffect::Ao)?;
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
        let initial = scene::frame(1, 1, e, [0.; 3], 0, q, false);
        producer.draw(initial)?;
        let off = lab.render(false, &producer.loan()?, false)?;
        assert!(off.work.is_none());
        let mut previous: Option<Prior> = None;
        for (seq, x, y, clock) in [(2, 0., 0., 0), (3, 0., 0., 0), (4, 0.41, 0.06, 33_333_333)] {
            let mut f = scene::frame(seq, 1, e, [x, y, 0.], clock, q, false);
            f.settings.strength = plan.primary.unwrap();
            producer.draw(f)?;
            let loan = producer.loan()?;
            let src = producer.observe()?;
            let before = lab.count();
            let receipt = lab.render(true, &loan, true)?;
            let w = receipt
                .work
                .ok_or("active profile AO unexpectedly bypassed")?;
            let obs = lab.observe(&receipt)?;
            let expected = if seq == 2 {
                History::NoPrevious
            } else {
                History::Reproject
            };
            if w.history() != expected {
                return Err("actual profile temporal history mismatch".into());
            }
            let counts = validate(w, &obs, &src, w.previous().and(previous.as_ref()))?;
            if seq == 4 && !(counts.contact > 0 && counts.shifted > 0 && counts.changed > 0) {
                return Err("actual profile moving witness absent".into());
            }
            let inputs = Inputs::from_geometry(f, &src)?;

            let wire = w
                .current()
                .march_constants()
                .map_err(|why| format!("profile current wire {why:?}"))?;
            let resolve = w.resolve_constants();
            if profile == Profile::Natural && seq == 2 {
                let mut wrong = wire;
                wrong[24..28].copy_from_slice(&1f32.to_le_bytes());
                assert!(
                    run.record(Sample {
                        source: inputs.clone(),
                        original: &src.original,
                        output: &obs.composite,
                        wire: &wrong,
                        extra_wire: Some(&resolve),
                        dispatches: lab.count() - before
                    })
                    .is_err()
                );
                assert!(
                    run.record(Sample {
                        source: inputs.clone(),
                        original: &src.original,
                        output: &obs.composite,
                        wire: &wire,
                        extra_wire: Some(&resolve),
                        dispatches: 0
                    })
                    .is_err()
                );
                let mut wrong = resolve;
                wrong[16..20].copy_from_slice(&0.25f32.to_le_bytes());
                assert!(
                    run.record(Sample {
                        source: inputs.clone(),
                        original: &src.original,
                        output: &obs.composite,
                        wire: &wire,
                        extra_wire: Some(&wrong),
                        dispatches: lab.count() - before
                    })
                    .is_err()
                );
            }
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
        if profile == Profile::Performance {
            matrix.verify_refusals(&run)?;
        }
        matrix.add(run)?;
    }
    matrix.finish(&g)
}
fn exercise(
    pack: &gge_shader_pack::AoOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    quality: Quality,
    bundle_dir: &Path,
    manifest: &[u8],
) -> R<()> {
    let g = Gpu::warp()?;
    let mut producer = producer::Producer::new(&g, surface)?;
    let mut lab = Lab::new(&g, pack);
    let e = scene::EXTENT;
    let f = scene::frame(1, 1, e, [0.; 3], 0, quality, false);
    producer.draw(f)?;
    let source = producer.loan()?;
    let original = producer.observe()?;
    let off = lab.render(false, &source, false)?;
    if !lab.original_exact(&off, &source)?
        || lab.allocated()
        || lab.count() != 0
        || g.floats(&source.current().original)? != original.original
    {
        return Err("cold AO off allocated or changed upstream".into());
    }
    let mut previous: Option<Prior> = None;
    let mut total = Counts::default();
    let mut moved = None;
    for (seq, x, y, time, cut, motion_enabled, reason) in [
        (2, 0., 0., 0, false, true, History::NoPrevious),
        (3, 0., 0., 0, false, true, History::Reproject),
        (4, 0.41, 0.06, 33_333_333, false, true, History::Reproject),
        (5, 0.5, 0.08, 66_666_666, true, true, History::Cut),
        (6, 0.55, 0.08, 100_000_000, false, false, History::NoMotion),
        (8, 0.6, 0.09, 133_333_333, false, true, History::Sequence),
    ] {
        let f = scene::frame(seq, 1, e, [x, y, 0.], time, quality, cut);
        producer.draw(f)?;
        let source = producer.loan()?;
        let scene = producer.observe()?;
        let receipt = lab.render(true, &source, motion_enabled)?;
        let work = receipt.work.ok_or("actual AO unexpectedly bypassed")?;
        if work.history() != reason {
            return Err(format!("AO history {:?} vs expected {reason:?}", work.history()).into());
        }
        let observed = lab.observe(&receipt)?;
        let counts = validate(
            work,
            &observed,
            &scene,
            work.previous().and(previous.as_ref()),
        )?;
        if seq == 3 {
            let p = previous.as_ref().ok_or("missing stationary AO prior")?;
            if observed.fresh != p.observed.fresh
                || observed.points != p.observed.points
                || observed.resolved != p.observed.resolved
            {
                return Err("same-camera stationary AO flickered".into());
            }
            let before = lab.count();
            if lab.render(true, &source, true).is_ok()
                || lab.count() != before
                || lab.observe(&receipt)? != observed
            {
                return Err("stale AO callback touched actual scratch/history".into());
            }
        }
        if seq == 4 {
            if counts.contact == 0
                || counts.far_neutral == 0
                || counts.sky == 0
                || counts.shifted == 0
                || counts.changed == 0
                || counts.rejected == 0
            {
                return Err(format!("actual motion/edge witnesses incomplete contact={} far={} sky={} shift={} changed={} reject={}",counts.contact,counts.far_neutral,counts.sky,counts.shifted,counts.changed,counts.rejected).into());
            }
            if visual_evidence::enabled() {
                let first = work
                    .current()
                    .march_constants()
                    .map_err(|e| format!("visual exact current constants: {e:?}"))?;
                let temporal = work.resolve_constants();
                visual_evidence::capture(
                    &g,
                    Capture {
                        case: Case {
                            effect: Effect::Ao,
                            quality: match quality {
                                Quality::Low => CaptureQuality::Low,
                                Quality::Balanced => CaptureQuality::Balanced,
                                Quality::High => CaptureQuality::High,
                            },
                        },
                        geometry: work.current(),
                        prior: work.previous(),
                        seed: None,
                        bundle_dir,
                        manifest,
                        programs: &[&pack.reconstruct, &pack.temporal, &pack.composite],
                        wires: &[
                            Wire {
                                program: "ao_reconstruct_cs",
                                slot: 0,
                                bytes: &first,
                            },
                            Wire {
                                program: "ao_temporal_cs",
                                slot: 0,
                                bytes: &temporal,
                            },
                        ],
                        original: &source.current().original.tex,
                        output: &receipt.texture,
                        verified_before: &scene.original,
                        verified_after: &observed.composite,
                    },
                )?;
            }
            moved = Some((counts.shifted, counts.changed, counts.rejected));
        }
        if work.previous().is_none() && observed.resolved != observed.fresh {
            return Err("fresh/no-motion/cut AO used old history".into());
        }
        total.pixels += counts.pixels;
        total.contact += counts.contact;
        total.far_neutral += counts.far_neutral;
        total.sky += counts.sky;
        previous = Some(Prior { observed, scene });
    }
    let before = lab.count();
    lab.sentinel()?;
    let f = scene::frame(9, 1, e, [0.65, 0.09, 0.], 160_000_000, quality, false);
    producer.draw(f)?;
    let loan = producer.loan()?;
    let upstream = producer.observe()?;
    let off = lab.render(false, &loan, true)?;
    if !lab.original_exact(&off, &loan)?
        || lab.count() != before
        || !lab.retained_sentinel()?
        || g.floats(&loan.current().original)? != upstream.original
    {
        return Err("active off touched AO scratch or upstream".into());
    }
    let mut f = scene::frame(10, 1, e, [0.65, 0.09, 0.], 190_000_000, quality, false);
    f.settings.strength = 0.;
    producer.draw(f)?;
    let loan = producer.loan()?;
    let off = lab.render(true, &loan, true)?;
    if !lab.original_exact(&off, &loan)? || lab.count() != before || !lab.retained_sentinel()? {
        return Err("zero-strength AO dispatched".into());
    }
    let f = scene::frame(11, 1, e, [0.65, 0.09, 0.], 220_000_000, quality, false);
    producer.draw(f)?;
    let loan = producer.loan()?;
    let obs_scene = producer.observe()?;
    let resume = lab.render(true, &loan, true)?;
    let work = resume.work.ok_or("resume AO")?;
    if work.previous().is_some() {
        return Err("AO resumed stale history".into());
    }
    validate(work, &lab.observe(&resume)?, &obs_scene, None)?;
    let before = lab.count();
    lab.sentinel()?;
    let mut f = scene::frame(12, 1, e, [0.65, 0.09, 0.], 250_000_000, quality, false);
    f.settings.radius_m = f32::NAN;
    producer.draw(f)?;
    let loan = producer.loan()?;
    if lab.render(true, &loan, true).is_ok() || lab.count() != before || !lab.retained_sentinel()? {
        return Err("malformed AO settings submitted".into());
    }
    let f = scene::frame(13, 1, e, [0.65, 0.09, 0.], 280_000_000, quality, false);
    producer.draw(f)?;
    let loan = producer.loan()?;
    let resume = lab.render(true, &loan, true)?;
    if resume.work.is_none_or(|w| w.previous().is_some()) {
        return Err("malformed attempt retained AO history".into());
    }
    let f = scene::frame(
        14,
        2,
        [33, 25],
        [0.65, 0.09, 0.],
        310_000_000,
        quality,
        false,
    );
    producer.draw(f)?;
    let loan = producer.loan()?;
    let scene = producer.observe()?;
    let r = lab.render(true, &loan, true)?;
    let w = r.work.ok_or("AO resize")?;
    if w.history() != History::Generation
        || w.previous().is_some()
        || gpu::id(&r.texture)? == gpu::id(&resume.texture)?
    {
        return Err("AO resize retained old native output/history".into());
    }
    let count = validate(w, &lab.observe(&r)?, &scene, None)?;
    total.pixels += count.pixels;
    lab.defence(f)?;
    g.device_ok()?;
    let (shifted, changed, rejected) = moved.ok_or("no actual motion witness")?;
    writeln!(
        std::io::stdout().lock(),
        "PASS owned AO driver=warp adapter={:?} feature_level={:#x} quality={quality:?} taps={} verified_pixels={} contact_pixels={} far_edge_neutral={} sky_neutral={} actual_shifted_history={} changed_history={} disocclusion_rejected={} master_off=original zero_strength=original stale=refused malformed=refused resize=fresh ambient_only=true native_GPU_timing=not_measured GTA=unverified dispatches={}",
        g.adapter,
        g.level,
        quality.kernel()[0] * quality.kernel()[1],
        total.pixels,
        total.contact,
        total.far_neutral,
        total.sky,
        shifted,
        changed,
        rejected,
        lab.count()
    )?;
    Ok(())
}
// Equal frame/epoch/clock metadata from a different actual native producer cannot
// authorize reusing A's previously resolved AO with B's previous geometry.
fn foreign_producer_history(
    pack: &gge_shader_pack::AoOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
) -> R<()> {
    let g = Gpu::warp()?;
    let mut a = producer::Producer::new(&g, surface)?;
    let mut b = producer::Producer::new(&g, surface)?;
    let mut lab = Lab::new(&g, pack);
    let frame = |n, cam| {
        scene::frame(
            n,
            1,
            scene::EXTENT,
            cam,
            n * 33_333_333,
            Quality::Balanced,
            false,
        )
    };
    let first = frame(1, [0.; 3]);
    a.draw(first)?;
    b.draw(first)?;
    let x = a.loan()?;
    let y = b.loan()?;
    if x.frame() != y.frame()
        || gpu::id(&x.current().depth.tex)? == gpu::id(&y.current().depth.tex)?
        || gpu::id(&x.current().normal.tex)? == gpu::id(&y.current().normal.tex)?
    {
        return Err(
            "foreign producer fixture lacks same-metadata/distinct actual native geometry".into(),
        );
    }
    let before = lab.render(true, &x, true)?;
    let first_actual = lab.observe(&before)?;
    let next = frame(2, [0.41, 0.06, 0.]);
    b.draw(next)?;
    let foreign = b.loan()?;
    let r = lab.render(true, &foreign, true)?;
    let w = r
        .work
        .ok_or("foreign valid frame should still render freshly")?;
    let actual = lab.observe(&r)?;
    if lab.observe(&before).is_ok() {
        return Err("old AO diagnostic receipt survived overwritten scratch".into());
    }
    if w.history() != History::NoMotion
        || w.previous().is_some()
        || actual.resolved != actual.fresh
        || actual.diagnostic.iter().any(|&v| v != [0., -1., -1., 0.])
        || actual.fresh == first_actual.fresh
    {
        return Err("equal-metadata foreign producer reused previously resolved AO".into());
    }
    let third = frame(3, [0.41, 0.06, 0.]);
    b.draw(third)?;
    let same = b.loan()?;
    let r = lab.render(true, &same, true)?;
    let actual = lab.observe(&r)?;
    if r.work.is_none_or(|w| w.history() != History::Reproject)
        || !actual.diagnostic.iter().any(|v| v[3] == 4.)
    {
        return Err("same-producer committed predecessor did not resume history".into());
    }
    let fourth = frame(4, [0.41, 0.06, 0.]);
    b.draw(fourth)?;
    let bypass = lab.render(false, &b.loan()?, true)?;
    if bypass.work.is_some() || lab.observe(&r).is_ok() {
        return Err("bypass retained stale AO evidence authority".into());
    }
    writeln!(
        std::io::stdout().lock(),
        "PASS AO exact native predecessor identity same_stamp_foreign=fresh own_predecessor=reproject stale_receipt=refused"
    )?;
    Ok(())
}
#[test]
fn actual_ao_fxcs_reflection_and_owned_d32_motion_warp_all_quality() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let fxc = fxc();
    build(&a, &fxc, &root.join("ao"));
    build(&b, &fxc, &root.join("ao"));
    let pack = verify_ao_owned_bundle(&a).unwrap();
    let second = verify_ao_owned_bundle(&b).unwrap();
    assert_eq!(pack.reconstruct, second.reconstruct);
    assert_eq!(pack.temporal, second.temporal);
    assert_eq!(pack.composite, second.composite);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::CloudTemporalLab).is_err());
    reflect(
        &pack.reconstruct,
        Some((
            "AoFrame",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("Metric", D3D_SVT_FLOAT),
                ("ExtentKernel", D3D_SVT_UINT),
            ],
        )),
        &["DeviceDepth", "WorldNormal"],
        &["FreshAo", "ViewPosition"],
    );
    reflect(
        &pack.temporal,
        Some((
            "AoResolve",
            &[
                ("PreviousProjection", D3D_SVT_FLOAT),
                ("CurrentOriginWeight", D3D_SVT_FLOAT),
                ("PreviousOrigin", D3D_SVT_FLOAT),
                ("ExtentHistory", D3D_SVT_UINT),
            ],
        )),
        &[
            "FreshAo",
            "CurrentPosition",
            "CurrentNormal",
            "MotionStatus",
            "PreviousAo",
            "PreviousDepth",
            "PreviousNormal",
        ],
        &["ResolvedAo", "Diagnostic"],
    );
    reflect(
        &pack.composite,
        None,
        &["OriginalColor", "OwnedAmbient", "ResolvedAo"],
        &["Composite"],
    );
    // Actual SDK FXC offline entry point for the additional runtime layout.
    // The existing three verified programs must stay byte-identical.
    let runtime_dir = scratch.path().join("runtime");
    build_layout(&runtime_dir, &fxc, &root.join("ao"), "build-ao-runtime-lab");
    let runtime_pack = gge_shader_pack::verify_ao_runtime_bundle(&runtime_dir).unwrap();
    assert!(
        runtime_pack.reconstruct == pack.reconstruct
            && runtime_pack.temporal == pack.temporal
            && runtime_pack.composite == pack.composite
    );
    assert!(gge_shader_pack::verify_ao_owned_bundle(&runtime_dir).is_err());
    assert!(gge_shader_pack::verify_ao_runtime_bundle(&a).is_err());
    let verified = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["verify-ao-runtime-lab", "--bundle"])
            .arg(&runtime_dir),
        "AO runtime bundle offline verify",
    );
    assert!(verified.status.success());
    let surface = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        exercise(&pack, &surface, q, &a, &manifest).unwrap();
    }
    profile_matrix(&pack, &surface, &manifest).unwrap();
    foreign_producer_history(&pack, &surface).unwrap();
    let p = b.join(Layout::AoOwnedLab.specs()[1].file);
    let mut tampered = fs::read(&p).unwrap();
    tampered[0] ^= 1;
    fs::write(p, tampered).unwrap();
    assert!(verify_ao_owned_bundle(&b).is_err());
    writeln!(
        std::io::stdout().lock(),
        "PASS actual AO FXC reflection reconstruct+temporal+ambient exact manifest_sha256={}",
        gge_shader_pack::sha256_hex(&fs::read(a.join("manifest.json")).unwrap())
    )
    .unwrap();
}
