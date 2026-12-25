//! Genuine SDK FXC / D3D11 WARP explicit cloud shadow fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_shadow_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact native D32/MRT helper; cloud shadow is one compute pass"
)]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "cloud_shadow_support/lab.rs"]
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
    cloud::{
        Settings,
        temporal::{self, Camera, Quality},
        weather::{Blend, Parameters, Profile},
    },
    cloud_shadow::{self, Frame, Pixel},
    verify_cloud_shadow_bundle, verify_cloud_temporal_bundle, verify_surface_motion_bundle,
};
use gpu::{Gpu, R};
use lab::{Lab, Observed, Provider};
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
            .args(["build-cloud-shadow-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "cloud shadow developer FXC build",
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
fn reflect_shadow(bytes: &[u8]) {
    let mut raw = std::ptr::null_mut();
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
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (0x0005_0050, 2, 10)
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!((x, y, z), (8, 8, 1));
    let cloud = [
        ("OriginTime", D3D_SVT_FLOAT),
        ("BoxMinExtinction", D3D_SVT_FLOAT),
        ("BoxMaxVariation", D3D_SVT_FLOAT),
        ("WindScale", D3D_SVT_FLOAT),
        ("SunDirectionG", D3D_SVT_FLOAT),
        ("SunRadiance", D3D_SVT_FLOAT),
        ("Ambient", D3D_SVT_FLOAT),
        ("ExtentStepsSeed", D3D_SVT_UINT),
        ("WeatherShape", D3D_SVT_FLOAT),
    ];
    let receiver = [
        ("ReceiverProjection", D3D_SVT_FLOAT),
        ("ShadowStrength", D3D_SVT_FLOAT),
    ];
    let mut buffers = std::collections::BTreeMap::from([
        ("CloudReference", cloud.as_slice()),
        ("ShadowReceiver", receiver.as_slice()),
    ]);
    for i in 0..desc.ConstantBuffers {
        let cb = unsafe { r.GetConstantBufferByIndex(i).unwrap() };
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut bd).unwrap();
        }
        let n = name(bd.Name);
        let fields = buffers
            .remove(n.as_str())
            .expect("unexpected cloud shadow cbuffer");
        assert_eq!(
            (bd.Size, bd.Variables),
            (fields.len() as u32 * 16, fields.len() as u32)
        );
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
    assert!(buffers.is_empty());
    let mut expected = std::collections::BTreeMap::from([
        ("CloudReference", (D3D_SIT_CBUFFER, 0)),
        ("ShadowReceiver", (D3D_SIT_CBUFFER, 1)),
    ]);
    for (i, n) in [
        "OwnedOriginal",
        "OwnedSunDirect",
        "NativeDepth",
        "NativeNormal",
        "ReceiverMask",
    ]
    .into_iter()
    .enumerate()
    {
        expected.insert(n, (D3D_SIT_TEXTURE, i as u32 + 2));
    }
    for (i, n) in ["ShadowColor", "ShadowOptical", "ShadowDiagnostic"]
        .into_iter()
        .enumerate()
    {
        expected.insert(n, (D3D_SIT_UAV_RWTYPED, i as u32 + 2));
    }
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        let n = name(b.Name);
        let (kind, slot) = expected
            .remove(n.as_str())
            .expect("included old march binding unexpectedly reachable");
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (kind, slot, 1));
        if kind != D3D_SIT_CBUFFER {
            assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
            assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        }
    }
    assert!(expected.is_empty());
}
fn frame(
    seq: u64,
    generation: u64,
    e: [u32; 2],
    camera: [f32; 3],
    clock: u64,
    quality: Quality,
    weather: Blend,
) -> Frame {
    let geometry = scene::frame(seq, generation, e, camera, clock, ao::Quality::Low, false);
    let params = Parameters {
        cloud: Settings {
            origin: camera,
            time_seconds: (clock as f64 / 1e9) as f32,
            box_min: [-1.6, 2., 3.7],
            box_max: [1.6, 5., 6.4],
            extinction_per_meter: 0.65,
            variation: 0.65,
            wind: [0.85, 0.28],
            noise_scale: 0.45,
            sun_direction: [0., 1., 0.],
            anisotropy: 0.35,
            sun_radiance: [2., 1.5, 1.],
            ambient: [0.3, 0.4, 0.5],
            steps: quality.steps(),
            seed: 0x1234_5678,
        },
        weather,
    };
    Frame {
        geometry,
        volume: temporal::Frame {
            generation,
            sequence: seq,
            extent: e,
            camera: Camera {
                origin: camera,
                right: [1., 0., 0.],
                up: [0., 1., 0.],
                forward: [0., 0., 1.],
                tan_half_fov: geometry.projection.tan_half_fov,
            },
            params,
            quality,
            cut: false,
        },
        strength: 1.,
    }
}
fn validate(w: cloud_shadow::Work, obs: &Observed, actual: &[Pixel]) -> R<[usize; 4]> {
    let f = w.frame();
    let e = f.geometry.extent;
    let n = (e[0] * e[1]) as usize;
    if [
        actual.len(),
        obs.color.len(),
        obs.optical.len(),
        obs.diagnostic.len(),
    ]
    .into_iter()
    .any(|a| a != n)
    {
        return Err("actual cloud shadow extents".into());
    }
    let mut counts = [0usize; 4];
    for (i, p) in actual.iter().enumerate() {
        let r = cloud_shadow::evaluate(w, [i as u32 % e[0], i as u32 / e[0]], *p)
            .map_err(|why| format!("{why:?}"))?;
        compare(
            obs.color[i],
            r.color,
            0.00012,
            0.001,
            "actual direct cloud shadow RGB",
            i,
        )?;
        compare(
            obs.optical[i],
            r.optical,
            0.0001,
            0.0008,
            "actual ground sun transmittance",
            i,
        )?;
        let changed = obs.color[i].map(f32::to_bits) != p.base.map(f32::to_bits);
        if obs.color[i][3].to_bits() != p.base[3].to_bits()
            || obs.diagnostic[i][..2] != r.diagnostic.map(|x| x as f32)[..2]
            || obs.diagnostic[i][2] != if changed { 1. } else { 0. }
            || obs.diagnostic[i][3] != 0.
            || obs.optical[i][3] != r.optical[3] as f32
        {
            return Err(format!("actual cloud receiver/hit/alpha {i}").into());
        }
        if r.diagnostic[1] == 1. {
            counts[0] += 1;
            counts[1] += usize::from(changed);
            let t = obs.optical[i][2];
            if !(0. ..=1.).contains(&t) {
                return Err("native T not finite/bounded".into());
            }
            for k in 0..3 {
                let base = f64::from(p.base[k]);
                let expected =
                    base - f64::from(p.direct[k]) * (1. - f64::from(t)) * f64::from(f.strength);
                if (f64::from(obs.color[i][k]) - expected).abs() > 0.0003
                    || f64::from(obs.color[i][k]) < base - f64::from(p.direct[k]) - 0.00001
                {
                    return Err("actual cloud shadow attenuated non-owned component".into());
                }
            }
        } else {
            counts[if r.diagnostic[0] == 1. { 2 } else { 3 }] += 1;
            if changed || obs.optical[i] != [0., 0., 1., 0.] {
                return Err("unqualified/missed actual shadow changed original".into());
            }
        }
    }
    if counts[0] == 0 || counts[2] == 0 || counts[3] == 0 {
        return Err(
            format!("actual cloud ground/hit/miss/unqualified witness vacuous {counts:?}").into(),
        );
    }
    Ok(counts)
}
struct Run {
    receipt: lab::Receipt,
    obs: Observed,
    actual: Vec<Pixel>,
    counts: [usize; 4],
}

fn profile_matrix(
    g: &Gpu,
    pack: &gge_shader_pack::CloudShadowPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    manifest: &[u8],
) -> R<()> {
    use profile_lab::{
        native::{Inputs, Matrix, Run as ProfileRun, Sample},
        policy::{Effect as LabEffect, Profile as LabProfile, Tier},
    };
    let mut matrix = Matrix::new(g, LabEffect::CloudShadow, 1, manifest, &[&pack.shadow])?;
    for profile in LabProfile::ALL {
        let mut run = ProfileRun::new(profile, LabEffect::CloudShadow)?;
        let plan = run.plan();
        let q = match plan.tier {
            Tier::Low => Quality::Low,
            Tier::Balanced => Quality::Balanced,
            Tier::High => Quality::High,
            Tier::Fixed => return Err("unexpected fixed profile".into()),
        };
        let mut p = Provider::new(g, surface)?;
        let mut lab = Lab::new(g, pack);
        let e = scene::EXTENT;
        {
            let seq = 2;
            let mut f = frame(seq, 1, e, [0.; 3], 0, q, Blend::endpoint(Profile::Storm));
            f.strength = plan.primary.unwrap();
            p.draw(f)?;
            let src = p.loan()?;
            let native = p.observe()?;
            let actual = src.observe(g)?;
            let before = lab.count();
            let receipt = lab.render(true, f, &src)?;
            let w = receipt.work().ok_or("active native profile bypassed")?;
            if w.frame().strength != plan.primary.unwrap() {
                return Err("actual profile Work settings disagree".into());
            }
            let obs = lab.observe(&receipt)?;
            if lab::qualified_chart(f, &native) != actual {
                return Err("profile actual cloud chart mismatch".into());
            }
            validate(w, &obs, &actual)?;
            let mut inputs = Inputs::from_geometry(f.geometry, &native)?;
            let original: Vec<_> = actual.iter().map(|p| p.base).collect();
            inputs.scalar(
                "surface-depth",
                &actual.iter().map(|p| p.depth).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "surface-normal",
                &actual.iter().map(|p| p.normal).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "direct",
                &actual.iter().map(|p| p.direct).collect::<Vec<_>>(),
            )?;
            inputs.rgba("mask", &actual.iter().map(|p| p.mask).collect::<Vec<_>>())?;

            let (wire, receiver) = w
                .constants()
                .map_err(|why| format!("profile cloud wire {why:?}"))?;
            run.record(Sample {
                source: inputs,
                original: &original,
                output: &obs.color,
                wire: &wire,
                extra_wire: Some(&receiver),
                dispatches: lab.count() - before,
            })?;
        }
        matrix.add(run)?;
    }
    matrix.finish(g)
}
fn run(g: &Gpu, p: &mut Provider<'_>, lab: &mut Lab<'_>, f: Frame) -> R<Run> {
    run_capture(g, p, lab, f, None)
}
fn run_capture(
    g: &Gpu,
    p: &mut Provider<'_>,
    lab: &mut Lab<'_>,
    f: Frame,
    capture: Option<(&Path, &[u8], &gge_shader_pack::CloudShadowPack)>,
) -> R<Run> {
    p.draw(f)?;
    let source = p.loan()?;
    let native = p.observe()?;
    let actual = source.observe(g)?;
    let expected = lab::qualified_chart(f, &native);
    if expected != actual
        || native.motion.len() != actual.len()
        || native.ambient.len() != actual.len()
        || native.truth.len() != actual.len()
    {
        return Err("actual owned ground/direct source chart mismatch".into());
    }
    let receipt = lab.render(true, f, &source)?;
    let w = receipt.work().ok_or("expected active shadow")?;
    let obs = lab.observe(&receipt)?;
    let counts = validate(w, &obs, &actual)?;
    if visual_evidence::enabled()
        && let Some((dir, manifest, pack)) = capture
    {
        let before: Vec<_> = actual.iter().map(|p| p.base).collect();
        let (wire, receiver) = w
            .constants()
            .map_err(|e| format!("cloud shadow wire: {e:?}"))?;
        visual_evidence::capture(
            g,
            Capture {
                case: Case {
                    effect: Effect::CloudShadow,
                    quality: match f.volume.quality {
                        Quality::Low => CaptureQuality::Low,
                        Quality::Balanced => CaptureQuality::Balanced,
                        Quality::High => CaptureQuality::High,
                    },
                },
                geometry: f.geometry,
                prior: None,
                seed: Some(f.volume.params.cloud.seed),
                bundle_dir: dir,
                manifest,
                programs: &[&pack.shadow],
                wires: &[
                    Wire {
                        program: "cloud_shadow_cs",
                        slot: 0,
                        bytes: &wire,
                    },
                    Wire {
                        program: "cloud_shadow_cs",
                        slot: 1,
                        bytes: &receiver,
                    },
                ],
                original: &source.base().tex,
                output: receipt.texture(),
                verified_before: &before,
                verified_after: &obs.color,
            },
        )?;
    }
    Ok(Run {
        receipt,
        obs,
        actual,
        counts,
    })
}
#[test]
fn actual_owned_cloud_shadow_fxc_warp_exact_weather_and_ground_direct() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let old = scratch.path().join("existing-temporal");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    build(&a, &compiler, &root.join("cloud"));
    build(&b, &compiler, &root.join("cloud"));
    let pack = verify_cloud_shadow_bundle(&a).unwrap();
    let second = verify_cloud_shadow_bundle(&b).unwrap();
    assert_eq!(pack.shadow, second.shadow);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::CloudTemporalLab).is_err());
    reflect_shadow(&pack.shadow);
    // Compile the actual original P06.1 march/resolve unchanged. Independently
    // verify its bundle, then compare actual WARP march T at native receiver rays.
    let built = bounded(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["build-cloud-temporal-lab", "--fxc"])
            .arg(&compiler)
            .arg("--shaders")
            .arg(root.join("cloud"))
            .arg("--out")
            .arg(&old),
        "existing cloud temporal FXC",
    );
    assert!(
        built.status.success(),
        "{} {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let original = verify_cloud_temporal_bundle(&old).unwrap();
    let surface_pack = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    let g = Gpu::warp().unwrap();
    profile_matrix(&g, &pack, &surface_pack, &manifest).unwrap();
    let other = Gpu::warp().unwrap();
    assert_ne!(gpu::id(&g.device).unwrap(), gpu::id(&other.device).unwrap());
    let storm = Blend::endpoint(Profile::Storm);
    let first = frame(1, 1, scene::EXTENT, [0.; 3], 0, Quality::High, storm);
    let mut foreign = Provider::new(&other, &surface_pack).unwrap();
    foreign.draw(first).unwrap();
    let src = foreign.loan().unwrap();
    let bytes = other.floats(src.base()).unwrap();
    let mut owner = Lab::new(&g, &pack);
    assert!(owner.render(false, first, &src).is_err());
    assert!(owner.render(true, first, &src).is_err());
    assert!(!owner.owner_bound() && !owner.allocated() && owner.count() == 0);
    assert_eq!(other.floats(src.base()).unwrap(), bytes);
    let mut p = Provider::new(&g, &surface_pack).unwrap();
    let one = run(&g, &mut p, &mut owner, first).unwrap();
    assert!(one.counts[1] > 0);
    let mut bad = p.loan().unwrap();
    bad.spoof_direct_for_fixture();
    assert!(owner.render(true, first, &bad).is_err());
    assert_eq!(owner.observe(&one.receipt).unwrap(), one.obs);
    drop(bad);
    let next = frame(
        2,
        1,
        scene::EXTENT,
        [0.; 3],
        10_000_000,
        Quality::High,
        storm,
    );
    p.draw(next).unwrap();
    let mut bad = p.loan().unwrap();
    bad.spoof_direct_for_fixture();
    owner.sentinel().unwrap();
    assert!(owner.render(true, next, &bad).is_err());
    drop(bad);
    assert_eq!(owner.count(), 1);
    assert!(owner.sentinel_retained().unwrap());
    assert!(owner.observe(&one.receipt).is_err());
    let fresh = run(
        &g,
        &mut p,
        &mut owner,
        frame(
            3,
            1,
            scene::EXTENT,
            [0.; 3],
            20_000_000,
            Quality::High,
            storm,
        ),
    )
    .unwrap();
    let src = p.loan().unwrap();
    let mut retag = fresh.receipt.work().unwrap().frame();
    retag.volume.params.cloud.seed ^= 1;
    assert!(owner.render(true, retag, &src).is_err());
    assert_eq!(owner.observe(&fresh.receipt).unwrap(), fresh.obs);
    drop(src);
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let mut p = Provider::new(&g, &surface_pack).unwrap();
        let mut lab = Lab::new(&g, &pack);
        let f = |seq, t, weather| frame(seq, 1, scene::EXTENT, [0.; 3], t, q, weather);
        let clear = f(1, 0, Blend::endpoint(Profile::Clear));
        p.draw(clear).unwrap();
        let src = p.loan().unwrap();
        let bytes = g.floats(src.base()).unwrap();
        let mut cold = Lab::new(&g, &pack);
        let bypass = cold.render(true, clear, &src).unwrap();
        assert!(bypass.work().is_none() && !cold.allocated() && cold.count() == 0);
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&src.base().tex).unwrap()
        );
        let mut off = clear;
        off.volume.params.cloud.extinction_per_meter = f32::NAN;
        let mut off_lab = Lab::new(&g, &pack);
        let b = off_lab.render(false, off, &src).unwrap();
        assert!(b.work().is_none() && !off_lab.allocated());
        assert_eq!(
            gpu::id(b.texture()).unwrap(),
            gpu::id(&src.base().tex).unwrap()
        );
        assert_eq!(g.floats(src.base()).unwrap(), bytes);
        drop(src);
        let bright = run_capture(
            &g,
            &mut p,
            &mut lab,
            f(2, 0, storm),
            Some((&a, &manifest, &pack)),
        )
        .unwrap();
        assert!(bright.counts[1] > 0);
        let half = run(
            &g,
            &mut p,
            &mut lab,
            f(
                3,
                0,
                Blend {
                    from: Profile::Clear,
                    to: Profile::Storm,
                    fraction: 0.5,
                },
            ),
        )
        .unwrap();
        assert_eq!(bright.actual, half.actual);
        let softened = bright
            .obs
            .optical
            .iter()
            .zip(&half.obs.optical)
            .filter(|(a, b)| b[2] > a[2] + 0.001)
            .count();
        assert!(softened > 0);
        let same = run(&g, &mut p, &mut lab, f(4, 0, storm)).unwrap();
        assert_eq!(same.obs, bright.obs);
        let wind = run(&g, &mut p, &mut lab, f(5, 1_000_000_000, storm)).unwrap();
        assert_eq!(wind.actual, same.actual);
        let advected = wind
            .obs
            .optical
            .iter()
            .zip(&same.obs.optical)
            .filter(|(a, b)| (a[2] - b[2]).abs() > 0.001)
            .count();
        assert!(advected > 0);
        let next = f(6, 1_010_000_000, storm);
        let mut foreign = Provider::new(&g, &surface_pack).unwrap();
        foreign.draw(next).unwrap();
        assert!(lab.render(true, next, &foreign.loan().unwrap()).is_err());
        assert_eq!(lab.observe(&wind.receipt).unwrap(), wind.obs);
        let mut tilted = next;
        tilted.volume.params.cloud.sun_direction = [0.6, 0.8, 0.];
        let tilted = run(&g, &mut p, &mut lab, tilted).unwrap();
        assert!(tilted.counts[1] > 0);
        assert!(lab.observe(&wind.receipt).is_err());
        let mut partial = f(7, 1_010_000_000, storm);
        partial.strength = 0.25;
        partial.volume.params.cloud.sun_direction = [0.6, 0.8, 0.];
        let partial = run(&g, &mut p, &mut lab, partial).unwrap();
        assert_eq!(partial.actual, tilted.actual);
        assert_eq!(partial.obs.optical, tilted.obs.optical);
        for (i, pixel) in partial.actual.iter().enumerate() {
            for k in 0..3 {
                let base = f64::from(pixel.base[k]);
                let expected = base + (f64::from(tilted.obs.color[i][k]) - base) * 0.25;
                assert!((f64::from(partial.obs.color[i][k]) - expected).abs() < 0.0003);
            }
        }
        // Newer honest invalid cloud wire is consumed by planner, no retained
        // old receipt; a stale/retagged proposal cannot acquire that authority.
        let mut invalid = f(8, 1_020_000_000, storm);
        invalid.volume.params.cloud.extinction_per_meter = f32::NAN;
        p.draw(invalid).unwrap();
        let src = p.loan().unwrap();
        let count = lab.count();
        lab.sentinel().unwrap();
        assert!(lab.render(true, invalid, &src).is_err());
        assert_eq!(lab.count(), count);
        assert!(lab.sentinel_retained().unwrap());
        assert!(lab.observe(&partial.receipt).is_err());
        drop(src);
        let mut below = f(9, 1_030_000_000, storm);
        below.volume.params.cloud.sun_direction = [0., 0., 1.];
        p.draw(below).unwrap();
        let src = p.loan().unwrap();
        let bytes = g.floats(src.base()).unwrap();
        let b = lab.render(true, below, &src).unwrap();
        assert!(b.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap());
        assert_eq!(
            gpu::id(b.texture()).unwrap(),
            gpu::id(&src.base().tex).unwrap()
        );
        assert_eq!(g.floats(src.base()).unwrap(), bytes);
        drop(src);
        let mut zero = f(10, 1_040_000_000, storm);
        zero.strength = f32::from_bits(1);
        p.draw(zero).unwrap();
        let src = p.loan().unwrap();
        let b = lab.render(true, zero, &src).unwrap();
        assert!(b.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap());
        assert_eq!(
            gpu::id(b.texture()).unwrap(),
            gpu::id(&src.base().tex).unwrap()
        );
        drop(src);
        let moved = run(
            &g,
            &mut p,
            &mut lab,
            frame(
                11,
                1,
                scene::EXTENT,
                [0.1, 0.1, 0.1],
                1_050_000_000,
                q,
                storm,
            ),
        )
        .unwrap();
        assert!(p.loan().unwrap().has_image_predecessor());
        let mut cut = frame(12, 2, [33, 25], [0.; 3], 1_060_000_000, q, storm);
        cut.geometry.camera_cut = true;
        cut.volume.cut = true;
        let resized = run(&g, &mut p, &mut lab, cut).unwrap();
        assert_ne!(
            gpu::id(resized.receipt.texture()).unwrap(),
            gpu::id(moved.receipt.texture()).unwrap()
        );
        assert!(lab.observe(&moved.receipt).is_err());
        assert!(resized.counts[1] > 0);
        let count_same_field = lab
            .compare_march(
                &original,
                resized.receipt.work().unwrap(),
                &resized.actual,
                &resized.obs,
            )
            .unwrap();
        assert!(count_same_field > 0);
        lab.defence(resized.receipt.work().unwrap(), &resized.actual)
            .unwrap();
        writeln!(std::io::stdout().lock(),"PASS owned cloud shadow driver=warp adapter={:?} feature_level={:#x} quality={q:?} rays={} shadowed={} box_miss={} unknown={} softened={} wind_changed={} actual_same_march_field_rays={} dispatches={} GPU_timing=not_measured GTA=unverified manifest_sha256={}",g.adapter,g.level,bright.counts[0],bright.counts[1],bright.counts[2],bright.counts[3],softened,advected,count_same_field,lab.count(),gge_shader_pack::sha256_hex(&manifest)).unwrap();
    }
    g.device_ok().unwrap();
    let file = b.join(Layout::CloudShadowLab.specs()[0].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_cloud_shadow_bundle(&b).is_err());
    std::io::stdout().lock().flush().unwrap();
}

#[test]
fn explicit_visual_writer_refuses_existing_or_aliased_targets() {
    visual_evidence::native::verify_io_contract().unwrap();
}
