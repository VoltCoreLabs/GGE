//! Genuine SDK FXC / D3D11 WARP explicit weather-light fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "weather_owned_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact native D32/MRT helper; weather is one compute pass"
)]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "weather_owned_support/lab.rs"]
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
// Exercise the exact independent read-only verifier against the existing
// actual private temporary weather pair and exact checked FXC bundle.
use visual_evidence::codec;
#[path = "../../test-harness/examples/evidence_input/mod.rs"]
#[allow(
    dead_code,
    reason = "cloud verifier also uses bounded single-file read"
)]
mod evidence_input;
#[path = "../examples/matched_visual_verify_support/native.rs"]
mod matched_native;

#[path = "../examples/matched_visual_verify_support/verify.rs"]
#[allow(
    dead_code,
    reason = "CLI displays additional verified receipt summary fields"
)]
mod matched_verify;
use gge_shader_pack::{
    Layout, ao, verify_surface_motion_bundle, verify_weather_light_bundle,
    weather_light::{self as wl, DAY_NS, Frame, Pixel, SECOND_NS, SolarPhase, Weather},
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
            .args(["build-weather-light-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "weather developer FXC build",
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
            .expect("unexpected actual weather binding");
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
    solar: u64,
    target: Option<Weather>,
    cut: bool,
) -> Frame {
    Frame {
        geometry: scene::frame(seq, generation, e, [0.; 3], clock, ao::Quality::Low, cut),
        solar_ns: solar,
        target,
        duration_ns: 10 * SECOND_NS,
    }
}
fn validate(
    w: wl::Work,
    obs: &Observed,
    src: &producer::Observed,
    actual: &lab::SourceObserved,
) -> R<usize> {
    let f = w.frame();
    let n = (f.geometry.extent[0] * f.geometry.extent[1]) as usize;
    let expected = chart::chart(f.geometry);
    if [
        actual.direct.len(),
        actual.ambient.len(),
        actual.sky.len(),
        actual.mask.len(),
        obs.color.len(),
        obs.diagnostic.len(),
        src.normal.len(),
        src.motion.len(),
        src.ambient.len(),
        src.truth.len(),
    ]
    .into_iter()
    .any(|a| a != n)
        || expected.direct != actual.direct
        || expected.ambient != actual.ambient
        || expected.sky != actual.sky
        || expected.mask != actual.mask
    {
        return Err("weather actual source inventory/chart mismatch".into());
    }
    let mut surfaces = 0;
    let mut sky = 0;
    let mut changed = 0;
    for i in 0..n {
        let r = wl::apply(
            w.lighting(),
            Pixel {
                base: src.original[i],
                direct: actual.direct[i],
                ambient: actual.ambient[i],
                sky: actual.sky[i],
                mask: actual.mask[i],
                depth: src.depth[i],
            },
        );
        compare(
            obs.color[i],
            r.color,
            0.00015,
            0.0003,
            "weather component-only actual RGB",
            i,
        )?;
        if obs.diagnostic[i] != r.diagnostic.map(|x| x as f32) || obs.diagnostic[i][0] != 1. {
            return Err(format!(
                "weather actual lane/decomposition {i}: {:?} != {:?}",
                obs.diagnostic[i], r.diagnostic
            )
            .into());
        }
        if obs.diagnostic[i][1] == 1. && src.truth[i].kind != scene::Kind::Sky {
            surfaces += 1;
        } else if obs.diagnostic[i][1] == 2. && src.truth[i].kind == scene::Kind::Sky {
            sky += 1;
        } else {
            return Err("unknown actual weather lane".into());
        }
        if obs.diagnostic[i][2] == 1. {
            changed += 1;
        } else if obs.color[i].map(f32::to_bits) != src.original[i].map(f32::to_bits) {
            return Err("unchanged weather channel/alpha not original bits".into());
        }
        if obs.color[i][3].to_bits() != src.original[i][3].to_bits() {
            return Err("weather changed straight alpha".into());
        }
    }
    if surfaces == 0 || sky == 0 || changed == 0 {
        return Err("weather native geometry/sky/changed witnesses vacuous".into());
    }
    Ok(changed)
}

fn profile_matrix(
    g: &Gpu,
    pack: &gge_shader_pack::WeatherLightPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    manifest: &[u8],
) -> R<()> {
    use profile_lab::{
        native::{Inputs, Matrix, Run as ProfileRun, Sample},
        policy::{Effect as LabEffect, Profile as LabProfile, Tier},
    };
    let mut matrix = Matrix::new(g, LabEffect::Weather, 3, manifest, &[&pack.color])?;
    for profile in LabProfile::ALL {
        let mut run = ProfileRun::new(profile, LabEffect::Weather)?;
        let plan = run.plan();
        if plan.tier != Tier::Fixed {
            return Err("unexpected sampled tier".into());
        }
        let mut p = Provider::new(g, surface)?;
        let mut lab = Lab::new(g, pack);
        let e = scene::EXTENT;
        for (seq, t, target) in [
            (2, 0, Weather::Clear),
            (3, 1, Weather::Rain),
            (4, 6, Weather::Rain),
        ] {
            let f = frame(
                seq,
                1,
                e,
                t * SECOND_NS,
                12 * 3600 * SECOND_NS,
                Some(target),
                false,
            );
            p.draw(f.geometry)?;
            let src = p.loan()?;
            let native = p.observe()?;
            let actual = src.observe(g)?;
            let before = lab.count();
            let receipt = lab.render(true, f, &src)?;
            let w = receipt.work().ok_or("active native profile bypassed")?;
            if plan.primary.is_some() || plan.secondary.is_some() {
                return Err("actual profile Work settings disagree".into());
            }
            let obs = lab.observe(&receipt)?;
            validate(w, &obs, &native, &actual)?;
            let mut inputs = Inputs::from_geometry(f.geometry, &native)?;
            inputs.rgba("direct", &actual.direct)?;
            inputs.rgba("component-ambient", &actual.ambient)?;
            inputs.rgba("sky", &actual.sky)?;
            inputs.rgba("mask", &actual.mask)?;
            let wire = w
                .constants()
                .map_err(|why| format!("profile weather wire {why:?}"))?;
            run.record(Sample {
                source: inputs,
                original: &native.original,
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
) -> R<(lab::Receipt, Observed, usize)> {
    run_capture(g, p, lab, f, None)
}
fn run_capture(
    g: &Gpu,
    p: &mut Provider<'_>,
    lab: &mut Lab<'_>,
    f: Frame,
    capture: Option<(&Path, &[u8], &gge_shader_pack::WeatherLightPack)>,
) -> R<(lab::Receipt, Observed, usize)> {
    p.draw(f.geometry)?;
    let source = p.loan()?;
    let native = p.observe()?;
    let actual = source.observe(g)?;
    let r = lab.render(true, f, &source)?;
    let w = r.work().ok_or("active weather unexpectedly bypassed")?;
    let obs = lab.observe(&r)?;
    let changed = validate(w, &obs, &native, &actual)?;
    if let Some((dir, manifest, pack)) = capture {
        let wire = w.constants().map_err(|e| format!("weather wire: {e:?}"))?;
        visual_evidence::native::capture_fixture(
            g,
            Capture {
                case: Case {
                    effect: Effect::Weather,
                    quality: CaptureQuality::Reference,
                },
                geometry: f.geometry,
                prior: None,
                seed: None,
                bundle_dir: dir,
                manifest,
                programs: &[&pack.color],
                wires: &[Wire {
                    program: "weather_light_cs",
                    slot: 0,
                    bytes: &wire,
                }],
                original: &source.base().tex,
                output: r.texture(),
                verified_before: &native.original,
                verified_after: &obs.color,
            },
            |case, bundle| {
                let r = matched_native::run(case, bundle)?;
                assert_eq!(r.case, "g11-weather-reference");
                assert!(r.changed_pixels > 0);
                assert_eq!(r.extent, scene::EXTENT);
                writeln!(
                    std::io::stdout().lock(),
                    "PASS read-only verifier actual existing native weather pair {}",
                    r.case
                )?;
                Ok(())
            },
        )?;
    }
    Ok((r, obs, changed))
}
#[test]
fn actual_owned_weather_light_fxc_native_warp_timeline_and_components() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    build(&a, &compiler, &root.join("weather"));
    build(&b, &compiler, &root.join("weather"));
    let pack = verify_weather_light_bundle(&a).unwrap();
    let second = verify_weather_light_bundle(&b).unwrap();
    assert_eq!(pack.color, second.color);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::ContactOwnedLab).is_err());
    reflect(
        &pack.color,
        Some((
            "WeatherLight",
            &[
                ("DirectCoefficient", D3D_SVT_FLOAT),
                ("AmbientCoefficient", D3D_SVT_FLOAT),
                ("SkyCoefficient", D3D_SVT_FLOAT),
                ("ExtentReserved", D3D_SVT_UINT),
            ],
        )),
        &[
            "LinearBase",
            "OwnedDirect",
            "OwnedAmbient",
            "OwnedSky",
            "SurfaceMask",
            "DeviceDepth",
        ],
        &["WeatherColor", "Diagnostic"],
    );
    let surface_pack = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    let g = Gpu::warp().unwrap();
    profile_matrix(&g, &pack, &surface_pack, &manifest).unwrap();
    // Two actual WARP devices; neither foreign OFF nor foreign ON can pin
    // a fresh Lab or consume its exact same-stamp rightful submission.
    let other_gpu = Gpu::warp().unwrap();
    assert_ne!(
        gpu::id(&g.device).unwrap(),
        gpu::id(&other_gpu.device).unwrap()
    );
    let mut other = Provider::new(&other_gpu, &surface_pack).unwrap();
    let first = frame(
        1,
        1,
        scene::EXTENT,
        0,
        12 * 3600 * SECOND_NS,
        Some(Weather::Clear),
        false,
    );
    other.draw(first.geometry).unwrap();
    let foreign = other.loan().unwrap();
    let foreign_source = other_gpu.floats(foreign.base()).unwrap();
    let mut owner_guard = Lab::new(&g, &pack);
    assert!(owner_guard.render(false, first, &foreign).is_err());
    assert!(owner_guard.render(true, first, &foreign).is_err());
    assert!(!owner_guard.owner_bound() && !owner_guard.allocated() && owner_guard.count() == 0);
    assert_eq!(other_gpu.floats(foreign.base()).unwrap(), foreign_source);
    let mut rightful = Provider::new(&g, &surface_pack).unwrap();
    let (own, own_image, _) = run(&g, &mut rightful, &mut owner_guard, first).unwrap();
    assert!(owner_guard.owner_bound() && owner_guard.allocated() && owner_guard.count() == 1);
    assert_eq!(owner_guard.observe(&own).unwrap(), own_image);
    writeln!(std::io::stdout().lock(),"PASS weather native two actual devices foreign_OFF_ON=refused_unbound rightful_same_stamp=accepted").unwrap();
    // Actual same-owner newer native view failure must invalidate timeline and
    // old receipt; a stale malformed loan must not consume the rightful anchor.
    let mut fault_provider = Provider::new(&g, &surface_pack).unwrap();
    let mut fault_lab = Lab::new(&g, &pack);
    let known = frame(
        1,
        1,
        scene::EXTENT,
        0,
        12 * 3600 * SECOND_NS,
        Some(Weather::Clear),
        false,
    );
    let (old, old_image, _) = run(&g, &mut fault_provider, &mut fault_lab, known).unwrap();
    let mut bad = fault_provider.loan().unwrap();
    bad.spoof_direct_for_fixture();
    assert!(fault_lab.render(true, known, &bad).is_err());
    assert_eq!(fault_lab.count(), 1);
    assert_eq!(fault_lab.observe(&old).unwrap(), old_image);
    drop(bad);
    fault_lab.sentinel().unwrap();
    let invalid = frame(
        2,
        1,
        scene::EXTENT,
        SECOND_NS,
        12 * 3600 * SECOND_NS,
        Some(Weather::Rain),
        false,
    );
    fault_provider.draw(invalid.geometry).unwrap();
    let mut bad = fault_provider.loan().unwrap();
    bad.spoof_direct_for_fixture();
    assert!(fault_lab.render(true, invalid, &bad).is_err());
    drop(bad);
    assert_eq!(fault_lab.count(), 1);
    assert!(fault_lab.sentinel_retained().unwrap());
    assert!(fault_lab.observe(&old).is_err());
    let resumed = frame(
        3,
        1,
        scene::EXTENT,
        2 * SECOND_NS,
        12 * 3600 * SECOND_NS,
        Some(Weather::Fog),
        false,
    );
    let (fresh, _, _) = run(&g, &mut fault_provider, &mut fault_lab, resumed).unwrap();
    assert_eq!(fresh.work().unwrap().weather(), Weather::Fog.profile());
    assert_eq!(fresh.work().unwrap().progress(), 1.);
    writeln!(std::io::stdout().lock(),"PASS weather same_owner_native_view_fault stale=nonmutating newer=invalidated recovery=known_endpoint").unwrap();
    let mut provider = Provider::new(&g, &surface_pack).unwrap();
    let mut lab = Lab::new(&g, &pack);
    let e = scene::EXTENT;
    let noon = 12 * 3600 * SECOND_NS;
    let f = frame(1, 1, e, 0, noon, None, false);
    provider.draw(f.geometry).unwrap();
    let source = provider.loan().unwrap();
    let original = provider.observe().unwrap().original;
    let mut cold = Lab::new(&g, &pack);
    let bypass = cold.render(false, f, &source).unwrap();
    assert!(bypass.work().is_none() && !cold.allocated() && cold.count() == 0);
    assert_eq!(
        gpu::id(bypass.texture()).unwrap(),
        gpu::id(&source.base().tex).unwrap()
    );
    let mut unknown = Lab::new(&g, &pack);
    assert!(
        unknown.render(true, f, &source).is_err() && !unknown.allocated() && unknown.count() == 0
    );
    assert_eq!(g.floats(source.base()).unwrap(), original);
    // Initial known weather from a private actual provider; no fabricated prior.
    let f = frame(2, 1, e, 0, noon, Some(Weather::Clear), false);
    let (clear, clear_image, mut changed) = run(&g, &mut provider, &mut lab, f).unwrap();
    assert_eq!(clear.work().unwrap().weather(), Weather::Clear.profile());
    let next = frame(3, 1, e, SECOND_NS, noon, Some(Weather::Rain), false);
    let mut foreign = Provider::new(&g, &surface_pack).unwrap();
    foreign.draw(next.geometry).unwrap();
    assert!(lab.render(true, next, &foreign.loan().unwrap()).is_err());
    assert_eq!(lab.count(), 1);
    assert_eq!(lab.observe(&clear).unwrap(), clear_image);
    let (start, start_image, c) = run(&g, &mut provider, &mut lab, next).unwrap();
    changed += c;
    // Actual SurfaceMotion correctly supplies no previous image after this
    // multi-second gap. Weather interpolation is tied to the same explicit
    // owner clock, never to stale image history.
    assert!(!provider.loan().unwrap().has_image_predecessor());
    assert_eq!(start.work().unwrap().progress(), 0.);
    assert_eq!(
        start.work().unwrap().lighting(),
        clear.work().unwrap().lighting()
    );
    assert_eq!(start_image, clear_image);
    assert!(lab.observe(&clear).is_err());
    let f = frame(4, 1, e, 6 * SECOND_NS, noon, Some(Weather::Rain), false);
    let (middle, middle_image, c) =
        run_capture(&g, &mut provider, &mut lab, f, Some((&a, &manifest, &pack))).unwrap();
    changed += c;
    assert_eq!(middle.work().unwrap().progress(), 0.5);
    assert_ne!(middle_image, start_image);
    let current_count = lab.count();
    assert!(lab.render(true, f, &provider.loan().unwrap()).is_err());
    assert_eq!(lab.count(), current_count);
    assert_eq!(lab.observe(&middle).unwrap(), middle_image);
    let mut same = frame(5, 1, e, 6 * SECOND_NS, noon, Some(Weather::Rain), false);
    same.duration_ns = 80 * SECOND_NS;
    let (repeat, repeat_image, c) = run(&g, &mut provider, &mut lab, same).unwrap();
    changed += c;
    assert_eq!(repeat.work().unwrap().progress(), 0.5);
    assert_eq!(repeat_image, middle_image);
    let f = frame(6, 1, e, 6 * SECOND_NS, noon, Some(Weather::Storm), false);
    let (interrupt, interrupt_image, c) = run(&g, &mut provider, &mut lab, f).unwrap();
    changed += c;
    assert_eq!(
        interrupt.work().unwrap().weather(),
        middle.work().unwrap().weather()
    );
    assert_eq!(interrupt_image, middle_image);
    let (half, half_image, c) = run(
        &g,
        &mut provider,
        &mut lab,
        frame(7, 1, e, 11 * SECOND_NS, noon, Some(Weather::Storm), false),
    )
    .unwrap();
    changed += c;
    assert_eq!(half.work().unwrap().progress(), 0.5);
    assert_ne!(half_image, interrupt_image);
    let (endpoint, endpoint_image, c) = run(
        &g,
        &mut provider,
        &mut lab,
        frame(8, 1, e, 16 * SECOND_NS, noon, Some(Weather::Storm), false),
    )
    .unwrap();
    changed += c;
    assert_eq!(endpoint.work().unwrap().weather(), Weather::Storm.profile());
    assert_eq!(endpoint.work().unwrap().progress(), 1.);
    assert_ne!(endpoint_image, half_image);
    let mut previous_receipt = endpoint;
    let count = lab.count();
    lab.sentinel().unwrap();
    let invalid = frame(
        9,
        1,
        e,
        17 * SECOND_NS,
        noon - 1,
        Some(Weather::Rain),
        false,
    );
    provider.draw(invalid.geometry).unwrap();
    assert!(
        lab.render(true, invalid, &provider.loan().unwrap())
            .is_err()
    );
    assert_eq!(lab.count(), count);
    assert!(lab.sentinel_retained().unwrap());
    assert!(lab.observe(&previous_receipt).is_err());
    let f = frame(10, 1, e, 18 * SECOND_NS, noon, None, false);
    provider.draw(f.geometry).unwrap();
    assert!(lab.render(true, f, &provider.loan().unwrap()).is_err());
    assert_eq!(lab.count(), count);
    assert!(lab.sentinel_retained().unwrap());
    let f = frame(11, 1, e, 19 * SECOND_NS, noon, None, false);
    provider.draw(f.geometry).unwrap();
    let source = provider.loan().unwrap();
    let off = lab.render(false, f, &source).unwrap();
    assert!(off.work().is_none());
    assert_eq!(
        gpu::id(off.texture()).unwrap(),
        gpu::id(&source.base().tex).unwrap()
    );
    assert_eq!(lab.count(), count);
    assert!(lab.sentinel_retained().unwrap());
    let mut seq = 12;
    let mut clock = 20 * SECOND_NS;
    let mut last = None;
    // All six exact weather modes on the identical owned solar/depth/component chart.
    for weather in Weather::ALL {
        let f = frame(seq, 1, e, clock, noon, Some(weather), true);
        let (r, obs, c) = run(&g, &mut provider, &mut lab, f).unwrap();
        changed += c;
        assert_eq!(r.work().unwrap().weather(), weather.profile());
        assert_eq!(r.work().unwrap().solar(), SolarPhase::Day.profile());
        if let Some(old) = last {
            assert_ne!(obs, old);
        }
        last = Some(obs);
        previous_receipt = r;
        seq += 1;
        clock += SECOND_NS;
    }
    // Six actual solar anchor endpoints, same explicit clear weather.
    for phase in SolarPhase::ALL {
        let f = frame(
            seq,
            1,
            e,
            clock,
            phase.anchor_seconds() * SECOND_NS,
            Some(Weather::Clear),
            true,
        );
        let (r, _, c) = run(&g, &mut provider, &mut lab, f).unwrap();
        changed += c;
        assert_eq!(r.work().unwrap().solar(), phase.profile());
        previous_receipt = r;
        seq += 1;
        clock += SECOND_NS;
    }
    let f = frame(seq, 2, [33, 25], clock, noon, Some(Weather::Clear), false);
    let (resized, _, c) = run(&g, &mut provider, &mut lab, f).unwrap();
    changed += c;
    assert_ne!(
        gpu::id(resized.texture()).unwrap(),
        gpu::id(previous_receipt.texture()).unwrap()
    );
    assert!(lab.observe(&previous_receipt).is_err());
    let mut wrap_provider = Provider::new(&g, &surface_pack).unwrap();
    let mut wrap = Lab::new(&g, &pack);
    let (_, old, c) = run(
        &g,
        &mut wrap_provider,
        &mut wrap,
        frame(1, 1, e, 0, DAY_NS - 1, Some(Weather::Clear), false),
    )
    .unwrap();
    changed += c;
    let (_, new, c) = run(
        &g,
        &mut wrap_provider,
        &mut wrap,
        frame(2, 1, e, 1, 0, Some(Weather::Clear), false),
    )
    .unwrap();
    changed += c;
    assert_eq!(old, new);
    lab.defence(f).unwrap();
    g.device_ok().unwrap();
    let file = b.join(Layout::WeatherLightLab.specs()[0].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_weather_light_bundle(&b).is_err());
    writeln!(std::io::stdout().lock(),"PASS owned weather light driver=warp adapter={:?} feature_level={:#x} native_changed_pixels={} dispatches={} wrap_dispatches={} modes=6 solar_anchors=6 interruption_exact=true no_unknown_source=true native_gpu_timing=not_measured GTA=unverified manifest_sha256={}",
        g.adapter,g.level,changed,lab.count(),wrap.count(),gge_shader_pack::sha256_hex(&manifest)).unwrap();
}
