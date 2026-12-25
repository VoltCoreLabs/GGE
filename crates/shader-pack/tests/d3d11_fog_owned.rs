//! Genuine SDK FXC / D3D11 WARP explicit fog fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "fog_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact native D32/MRT helper; fog is one compute pass"
)]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "fog_support/lab.rs"]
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
    fog::{self, Frame, Light, Pixel, Quality, Settings},
    verify_fog_owned_bundle, verify_surface_motion_bundle,
    weather_light::{self as wl, DAY_NS, SECOND_NS, Weather},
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
            .args(["build-fog-owned-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "fog developer FXC build",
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
            .expect("unexpected actual fog binding");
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
    clock: u64,
    target: Option<Weather>,
    quality: Quality,
    cut: bool,
) -> Frame {
    Frame {
        weather: wl::Frame {
            geometry: scene::frame(seq, generation, e, [0.; 3], clock, ao::Quality::Low, cut),
            solar_ns: 12 * 3600 * SECOND_NS,
            target,
            duration_ns: 10 * SECOND_NS,
        },
        settings: Settings {
            density_scale: 1.,
            max_distance: 80.,
            base_height: 0.,
            anisotropy: 0.35,
            quality,
        },
        light: Light {
            to_sun: [0., 0.6, -0.8],
            direct: [2., 1.5, 1.],
            ambient: [0.3, 0.4, 0.8],
        },
    }
}
fn validate(
    w: fog::Work,
    obs: &Observed,
    src: &producer::Observed,
    actual: &lab::SourceObserved,
) -> R<[usize; 5]> {
    let f = w.frame();
    let g = f.weather.geometry;
    let n = (g.extent[0] * g.extent[1]) as usize;
    let expected = chart::chart(g);
    if [
        actual.original.len(),
        actual.front.len(),
        actual.front_depth.len(),
        actual.mask.len(),
        obs.color.len(),
        obs.optical.len(),
        obs.diagnostic.len(),
        src.original.len(),
        src.normal.len(),
        src.motion.len(),
        src.ambient.len(),
        src.depth.len(),
        src.truth.len(),
    ]
    .into_iter()
    .any(|a| a != n)
        || expected.original != actual.original
        || expected.front != actual.front
        || expected.front_depth != actual.front_depth
        || expected.mask != actual.mask
    {
        return Err("fog actual separate input inventory mismatch".into());
    }
    let mut counts = [0usize; 5];
    for i in 0..n {
        // Actual native background and D32 depth are independently observed by
        // the existing actual geometry producer, not fabricated CPU substitutes.
        let p = Pixel {
            original: actual.original[i],
            background: src.original[i],
            back_depth: src.depth[i],
            front: actual.front[i],
            front_depth: actual.front_depth[i],
            mask: actual.mask[i],
        };
        let r = fog::evaluate(w, [i as u32 % g.extent[0], i as u32 / g.extent[0]], p)
            .map_err(|why| format!("{why:?}"))?;
        compare(
            obs.color[i],
            r.color,
            0.00015,
            0.001,
            "fog actual radiance",
            i,
        )?;
        compare(
            obs.optical[i],
            r.optical,
            0.00008,
            0.0008,
            "fog actual metric optical",
            i,
        )?;
        if obs.diagnostic[i] != r.diagnostic.map(|x| x as f32) || obs.diagnostic[i][2] != 1. {
            return Err(format!(
                "fog actual validity/front/samples {i} {:?} != {:?}",
                obs.diagnostic[i], r.diagnostic
            )
            .into());
        }
        if obs.color[i][3].to_bits() != p.original[3].to_bits() {
            return Err("fog changed original alpha".into());
        }
        if !(0. ..=1.).contains(&obs.optical[i][2])
            || !(obs.optical[i][2]..=1.).contains(&obs.optical[i][3])
        {
            return Err("actual transmittance outside bounded physical interval".into());
        }
        counts[usize::from(src.truth[i].kind == scene::Kind::Sky)] += 1;
        counts[2] += usize::from(obs.diagnostic[i][1] > 0.);
        counts[3] += usize::from(obs.diagnostic[i][0] > w.frame().settings.quality.steps() as f32);
        counts[4] += usize::from(obs.color[i].map(f32::to_bits) != p.original.map(f32::to_bits));
    }
    if counts.contains(&0) {
        return Err(format!(
            "fog native geometry/sky/coverage/split/changed witnesses vacuous {counts:?}"
        )
        .into());
    }
    Ok(counts)
}

fn profile_matrix(
    g: &Gpu,
    pack: &gge_shader_pack::FogOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    manifest: &[u8],
) -> R<()> {
    use profile_lab::{
        native::{Inputs, Matrix, Run as ProfileRun, Sample},
        policy::{Effect as LabEffect, Profile as LabProfile, Tier},
    };
    let mut matrix = Matrix::new(g, LabEffect::Fog, 3, manifest, &[&pack.volume])?;
    for profile in LabProfile::ALL {
        let mut run = ProfileRun::new(profile, LabEffect::Fog)?;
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
        for (seq, t, target) in [
            (2, 0, Weather::Clear),
            (3, 1, Weather::Fog),
            (4, 6, Weather::Fog),
        ] {
            let mut f = frame(seq, 1, e, t * SECOND_NS, Some(target), q, false);
            f.settings.density_scale = plan.primary.unwrap();
            p.draw(f.weather.geometry)?;
            let src = p.loan()?;
            let native = p.observe()?;
            let actual = src.observe(g)?;
            let before = lab.count();
            let receipt = lab.render(true, f, &src)?;
            let w = receipt.work().ok_or("active native profile bypassed")?;
            if w.frame().settings.density_scale != plan.primary.unwrap() {
                return Err("actual profile Work settings disagree".into());
            }
            let obs = lab.observe(&receipt)?;
            validate(w, &obs, &native, &actual)?;
            let mut inputs = Inputs::from_geometry(f.weather.geometry, &native)?;
            inputs.rgba("front", &actual.front)?;
            inputs.scalar("front-depth", &actual.front_depth)?;
            inputs.rgba("front-mask", &actual.mask)?;
            let expected_density = if seq == 4 {
                ((f64::from(fog::Medium::profile(Weather::Clear).density)
                    + f64::from(fog::Medium::profile(Weather::Fog).density))
                    * 0.5) as f32
            } else {
                fog::Medium::profile(Weather::Clear).density
            };
            let expected_sigma = expected_density * plan.primary.unwrap();
            let wire = w.constants();
            if w.medium().density.to_bits() != expected_density.to_bits()
                || w.sigma().to_bits() != expected_sigma.to_bits()
                || u32::from_le_bytes(wire[32..36].try_into().unwrap()) != expected_sigma.to_bits()
            {
                return Err("actual profile fog density/strength wire differs from matched owner transition".into());
            }
            run.record(Sample {
                source: inputs,
                original: &actual.original,
                output: &obs.color,
                wire: &wire,
                extra_wire: None,
                dispatches: lab.count() - before,
            })?;
        }
        matrix.add(run)?;
    }
    matrix.finish(g)
}
fn run(
    g: &Gpu,
    p: &mut Provider<'_>,
    lab: &mut Lab<'_>,
    f: Frame,
) -> R<(lab::Receipt, Observed, [usize; 5])> {
    run_capture(g, p, lab, f, None)
}
fn run_capture(
    g: &Gpu,
    p: &mut Provider<'_>,
    lab: &mut Lab<'_>,
    f: Frame,
    capture: Option<(&Path, &[u8], &gge_shader_pack::FogOwnedPack)>,
) -> R<(lab::Receipt, Observed, [usize; 5])> {
    p.draw(f.weather.geometry)?;
    let source = p.loan()?;
    let native = p.observe()?;
    let actual = source.observe(g)?;
    let r = lab.render(true, f, &source)?;
    let obs = lab.observe(&r)?;
    let w = r.work().ok_or("active fog unexpectedly bypassed")?;
    let counts = validate(w, &obs, &native, &actual)?;
    if visual_evidence::enabled()
        && let Some((dir, manifest, pack)) = capture
    {
        let wire = w.constants();
        visual_evidence::capture(
            g,
            Capture {
                case: Case {
                    effect: Effect::Fog,
                    quality: match f.settings.quality {
                        Quality::Low => CaptureQuality::Low,
                        Quality::Balanced => CaptureQuality::Balanced,
                        Quality::High => CaptureQuality::High,
                    },
                },
                geometry: f.weather.geometry,
                prior: None,
                seed: None,
                bundle_dir: dir,
                manifest,
                programs: &[&pack.volume],
                wires: &[Wire {
                    program: "fog_volume_cs",
                    slot: 0,
                    bytes: &wire,
                }],
                original: &source.base().tex,
                output: r.texture(),
                verified_before: &actual.original,
                verified_after: &obs.color,
            },
        )?;
    }
    Ok((r, obs, counts))
}
#[test]
fn actual_owned_fog_fxc_native_warp_metric_medium_and_front_coverage() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    build(&a, &compiler, &root.join("fog"));
    build(&b, &compiler, &root.join("fog"));
    let pack = verify_fog_owned_bundle(&a).unwrap();
    let second = verify_fog_owned_bundle(&b).unwrap();
    assert_eq!(pack.volume, second.volume);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::WeatherLightLab).is_err());
    reflect(
        &pack.volume,
        Some((
            "FogVolume",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("CameraDistance", D3D_SVT_FLOAT),
                ("Medium", D3D_SVT_FLOAT),
                ("SunDirection", D3D_SVT_FLOAT),
                ("SunRadiance", D3D_SVT_FLOAT),
                ("AmbientRadiance", D3D_SVT_FLOAT),
                ("MediumTint", D3D_SVT_FLOAT),
                ("ExtentSteps", D3D_SVT_UINT),
            ],
        )),
        &[
            "Original",
            "Background",
            "BackDepth",
            "FrontLayer",
            "FrontDepth",
            "SurfaceMask",
        ],
        &["FogColor", "OpticalDiagnostic", "SampleDiagnostic"],
    );
    let surface_pack = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    let g = Gpu::warp().unwrap();
    profile_matrix(&g, &pack, &surface_pack, &manifest).unwrap();
    let other_gpu = Gpu::warp().unwrap();
    assert_ne!(
        gpu::id(&g.device).unwrap(),
        gpu::id(&other_gpu.device).unwrap()
    );
    let mut foreign = Provider::new(&other_gpu, &surface_pack).unwrap();
    let first = frame(
        1,
        1,
        scene::EXTENT,
        0,
        Some(Weather::Clear),
        Quality::High,
        false,
    );
    foreign.draw(first.weather.geometry).unwrap();
    let foreign_source = foreign.loan().unwrap();
    let foreign_bytes = other_gpu.floats(foreign_source.base()).unwrap();
    let mut lab = Lab::new(&g, &pack);
    assert!(lab.render(false, first, &foreign_source).is_err());
    assert!(lab.render(true, first, &foreign_source).is_err());
    assert!(!lab.owner_bound() && !lab.allocated() && lab.count() == 0);
    assert_eq!(
        other_gpu.floats(foreign_source.base()).unwrap(),
        foreign_bytes
    );
    let mut p = Provider::new(&g, &surface_pack).unwrap();
    let (own, own_image, _) = run(&g, &mut p, &mut lab, first).unwrap();
    assert!(lab.owner_bound() && lab.allocated() && lab.count() == 1);
    assert_eq!(lab.observe(&own).unwrap(), own_image);
    // Stale same-owner malformed actual view must not consume current; newer
    // invalid native evidence invalidates old receipt and forces fresh endpoint.
    let mut bad = p.loan().unwrap();
    bad.spoof_front_for_fixture();
    assert!(lab.render(true, first, &bad).is_err());
    assert_eq!(lab.observe(&own).unwrap(), own_image);
    drop(bad);
    let invalid = frame(
        2,
        1,
        scene::EXTENT,
        SECOND_NS,
        Some(Weather::Rain),
        Quality::High,
        false,
    );
    p.draw(invalid.weather.geometry).unwrap();
    let mut bad = p.loan().unwrap();
    bad.spoof_front_for_fixture();
    lab.sentinel().unwrap();
    assert!(lab.render(true, invalid, &bad).is_err());
    drop(bad);
    assert_eq!(lab.count(), 1);
    assert!(lab.sentinel_retained().unwrap());
    assert!(lab.observe(&own).is_err());
    let resumed = frame(
        3,
        1,
        scene::EXTENT,
        2 * SECOND_NS,
        Some(Weather::Fog),
        Quality::High,
        false,
    );
    let (r, _, _) = run(&g, &mut p, &mut lab, resumed).unwrap();
    assert_eq!(
        r.work().unwrap().medium(),
        fog::Medium::profile(Weather::Fog)
    );
    assert_eq!(r.work().unwrap().progress(), 1.);
    let mut zero = frame(
        4,
        1,
        scene::EXTENT,
        3 * SECOND_NS,
        Some(Weather::Clear),
        Quality::High,
        false,
    );
    zero.settings.density_scale = f32::MIN_POSITIVE;
    p.draw(zero.weather.geometry).unwrap();
    let src = p.loan().unwrap();
    let bytes = g.floats(src.base()).unwrap();
    let mut retagged = zero;
    retagged.weather.geometry.origin[0] = 0.1;
    assert!(lab.render(true, retagged, &src).is_err());
    assert!(lab.observe(&r).is_ok());
    let count = lab.count();
    lab.sentinel().unwrap();
    let bypass = lab.render(true, zero, &src).unwrap();
    assert!(bypass.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap());
    assert_eq!(
        gpu::id(bypass.texture()).unwrap(),
        gpu::id(&src.base().tex).unwrap()
    );
    assert_eq!(g.floats(src.base()).unwrap(), bytes);
    assert!(lab.observe(&r).is_err());
    drop(src);
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let mut p = Provider::new(&g, &surface_pack).unwrap();
        let mut lab = Lab::new(&g, &pack);
        let f = |seq, t, target| frame(seq, 1, scene::EXTENT, t * SECOND_NS, target, q, false);
        let unknown = f(1, 0, None);
        p.draw(unknown.weather.geometry).unwrap();
        let src = p.loan().unwrap();
        let src_bytes = g.floats(src.base()).unwrap();
        let mut cold = Lab::new(&g, &pack);
        let bypass = cold.render(false, unknown, &src).unwrap();
        assert!(bypass.work().is_none() && !cold.allocated() && cold.count() == 0);
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&src.base().tex).unwrap()
        );
        let mut no_weather = Lab::new(&g, &pack);
        assert!(
            no_weather.render(true, unknown, &src).is_err()
                && !no_weather.allocated()
                && no_weather.count() == 0
        );
        let mut zero = unknown;
        zero.weather.target = Some(Weather::Clear);
        zero.settings.density_scale = f32::MIN_POSITIVE;
        let mut zero_lab = Lab::new(&g, &pack);
        let bypass = zero_lab.render(true, zero, &src).unwrap();
        assert!(bypass.work().is_none() && !zero_lab.allocated() && zero_lab.count() == 0);
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&src.base().tex).unwrap()
        );
        assert_eq!(g.floats(src.base()).unwrap(), src_bytes);
        drop(src);
        let (initial, initial_image, mut counts) =
            run(&g, &mut p, &mut lab, f(2, 0, Some(Weather::Clear))).unwrap();
        let add = |total: &mut [usize; 5], v: [usize; 5]| {
            for (a, b) in total.iter_mut().zip(v) {
                *a += b;
            }
        };
        let next = f(3, 1, Some(Weather::Fog));
        let mut different = Provider::new(&g, &surface_pack).unwrap();
        different.draw(next.weather.geometry).unwrap();
        assert!(lab.render(true, next, &different.loan().unwrap()).is_err());
        assert_eq!(lab.observe(&initial).unwrap(), initial_image);
        assert_eq!(lab.count(), 1);
        let (start, start_image, c) = run(&g, &mut p, &mut lab, next).unwrap();
        add(&mut counts, c);
        assert!(!p.loan().unwrap().has_image_predecessor());
        assert_eq!(start.work().unwrap().progress(), 0.);
        assert_eq!(start_image, initial_image);
        assert!(lab.observe(&initial).is_err());
        let middle_frame = f(4, 6, Some(Weather::Fog));
        let (middle, middle_image, c) = run_capture(
            &g,
            &mut p,
            &mut lab,
            middle_frame,
            Some((&a, &manifest, &pack)),
        )
        .unwrap();
        add(&mut counts, c);
        assert_eq!(middle.work().unwrap().progress(), 0.5);
        assert_ne!(middle_image, start_image);
        assert!(lab.render(true, middle_frame, &p.loan().unwrap()).is_err());
        assert_eq!(lab.observe(&middle).unwrap(), middle_image);
        let mut repeat = f(5, 6, Some(Weather::Fog));
        repeat.weather.duration_ns = 80 * SECOND_NS;
        let (same, same_image, c) = run(&g, &mut p, &mut lab, repeat).unwrap();
        add(&mut counts, c);
        assert_eq!(same.work().unwrap().progress(), 0.5);
        assert_eq!(same_image, middle_image);
        let (interrupt, interrupt_image, c) =
            run(&g, &mut p, &mut lab, f(6, 6, Some(Weather::Rain))).unwrap();
        add(&mut counts, c);
        assert_eq!(
            interrupt.work().unwrap().medium(),
            middle.work().unwrap().medium()
        );
        assert_eq!(interrupt_image, middle_image);
        let (end, end_image, c) = run(&g, &mut p, &mut lab, f(7, 16, Some(Weather::Rain))).unwrap();
        add(&mut counts, c);
        assert_eq!(
            end.work().unwrap().medium(),
            fog::Medium::profile(Weather::Rain)
        );
        assert_ne!(end_image, interrupt_image);
        let count = lab.count();
        lab.sentinel().unwrap();
        let off = f(8, 17, Some(Weather::Storm));
        p.draw(off.weather.geometry).unwrap();
        let source = p.loan().unwrap();
        let bytes = g.floats(source.base()).unwrap();
        let bypass = lab.render(false, off, &source).unwrap();
        assert!(
            bypass.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap()
        );
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&source.base().tex).unwrap()
        );
        assert_eq!(g.floats(source.base()).unwrap(), bytes);
        assert!(lab.observe(&end).is_err());
        drop(source);
        let (after, _, c) = run(&g, &mut p, &mut lab, f(9, 18, Some(Weather::Storm))).unwrap();
        add(&mut counts, c);
        assert_eq!(
            after.work().unwrap().medium(),
            fog::Medium::profile(Weather::Storm)
        );
        let mut moving = f(10, 19, Some(Weather::Snow));
        moving.weather.geometry.origin = [0.1, 0.1, 0.1];
        let (moved, _, c) = run(&g, &mut p, &mut lab, moving).unwrap();
        add(&mut counts, c);
        assert!(lab.observe(&after).is_err());
        let mut cut = f(11, 20, Some(Weather::Overcast));
        cut.weather.geometry.camera_cut = true;
        let (cut_receipt, _, c) = run(&g, &mut p, &mut lab, cut).unwrap();
        add(&mut counts, c);
        assert_eq!(
            cut_receipt.work().unwrap().medium(),
            fog::Medium::profile(Weather::Overcast)
        );
        assert!(lab.observe(&moved).is_err());
        let resized = frame(
            12,
            2,
            [33, 25],
            21 * SECOND_NS,
            Some(Weather::Clear),
            q,
            false,
        );
        let (resized_receipt, _, c) = run(&g, &mut p, &mut lab, resized).unwrap();
        add(&mut counts, c);
        assert_ne!(
            gpu::id(resized_receipt.texture()).unwrap(),
            gpu::id(cut_receipt.texture()).unwrap()
        );
        assert!(lab.observe(&cut_receipt).is_err());
        // All six actual explicit medium profiles, not inferred weather.
        for (i, target) in Weather::ALL.into_iter().enumerate() {
            let f = frame(
                13 + i as u64,
                2,
                [33, 25],
                (22 + i as u64) * SECOND_NS,
                Some(target),
                q,
                true,
            );
            let (r, _, c) = run(&g, &mut p, &mut lab, f).unwrap();
            add(&mut counts, c);
            assert_eq!(r.work().unwrap().medium(), fog::Medium::profile(target));
        }
        let mut wrap_p = Provider::new(&g, &surface_pack).unwrap();
        let mut wrap_lab = Lab::new(&g, &pack);
        let mut pre = f(1, 0, Some(Weather::Clear));
        pre.weather.solar_ns = DAY_NS - 1;
        let (_, old, c) = run(&g, &mut wrap_p, &mut wrap_lab, pre).unwrap();
        add(&mut counts, c);
        let mut post = f(2, 0, Some(Weather::Clear));
        post.weather.geometry.clock_ns = 1;
        post.weather.solar_ns = 0;
        let (_, new, c) = run(&g, &mut wrap_p, &mut wrap_lab, post).unwrap();
        add(&mut counts, c);
        assert_eq!(old, new);
        lab.defence(resized).unwrap();
        writeln!(std::io::stdout().lock(),"PASS owned fog driver=warp adapter={:?} feature_level={:#x} quality={q:?} geometry={} sky={} front={} split={} changed={} dispatches={} wrap_dispatches={} GPU_timing=not_measured GTA=unverified manifest_sha256={}",g.adapter,g.level,counts[0],counts[1],counts[2],counts[3],counts[4],lab.count(),wrap_lab.count(),gge_shader_pack::sha256_hex(&manifest)).unwrap();
    }
    g.device_ok().unwrap();
    let file = b.join(Layout::FogOwnedLab.specs()[0].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_fog_owned_bundle(&b).is_err());
    std::io::stdout().lock().flush().unwrap();
}
