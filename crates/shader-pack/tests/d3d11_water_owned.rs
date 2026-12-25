//! Genuine SDK FXC / D3D11 WARP explicit water/wetness fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "water_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact native D32/MRT helper; water is one compute pass"
)]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "water_support/lab.rs"]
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
    Layout, ao, verify_surface_motion_bundle, verify_water_owned_bundle,
    water::{self, Frame, Light, Pixel, Quality, Settings},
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
            .args(["build-water-owned-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "water developer FXC build",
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
            .expect("unexpected actual water binding");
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
            water_strength: 1.,
            wetness_strength: 1.,
            max_distance: 10.,
            thickness: 0.35,
            absorption: [0.18, 0.08, 0.035],
            quality,
        },
        light: Light {
            to_sun: [0., 0.8, -0.6],
            radiance: [2., 1.5, 1.],
        },
    }
}
fn validate(w: water::Work, obs: &Observed, actual: &[Pixel]) -> R<[usize; 5]> {
    let f = w.frame();
    let g = f.weather.geometry;
    let n = (g.extent[0] * g.extent[1]) as usize;
    if [
        actual.len(),
        obs.color.len(),
        obs.reflection.len(),
        obs.transmission.len(),
        obs.diagnostic.len(),
    ]
    .into_iter()
    .any(|a| a != n)
    {
        return Err("water actual output/input extent".into());
    }
    let mut counts = [0usize; 5];
    for (i, p) in actual.iter().enumerate() {
        let r = water::evaluate(w, [i as u32 % g.extent[0], i as u32 / g.extent[0]], actual)
            .map_err(|why| format!("{why:?}"))?;
        compare(
            obs.color[i],
            r.color,
            0.00015,
            0.001,
            "water actual radiance",
            i,
        )?;
        compare(
            obs.reflection[i],
            r.reflection,
            0.00008,
            0.0008,
            "actual reflected depth/path",
            i,
        )?;
        compare(
            obs.transmission[i],
            r.transmission,
            0.00008,
            0.0008,
            "actual transmitted depth/path",
            i,
        )?;
        compare(
            obs.diagnostic[i],
            r.diagnostic,
            0.00008,
            0.0008,
            "water actual diagnostics",
            i,
        )?;
        if obs.color[i][3].to_bits() != p.original[3].to_bits()
            || obs.diagnostic[i][0] != r.diagnostic[0] as f32
            || obs.diagnostic[i][2..] != r.diagnostic.map(|x| x as f32)[2..]
        {
            return Err(format!("actual water alpha/lane/count {i}").into());
        }
        if r.diagnostic[0] == 3. {
            counts[0] += 1;
            for (hit, expected) in [
                (obs.reflection[i], r.reflection),
                (obs.transmission[i], r.transmission),
            ] {
                if hit[..2] != expected.map(|x| x as f32)[..2]
                    || hit[3] <= 0.
                    || hit[3] > f.settings.max_distance + 0.001
                {
                    return Err("actual hit texel/path not exact qualified ray".into());
                }
            }
            // Independent analytic Schlick and exponential RGB composition over
            // the actual native hit sample, not the shader's claimed output.
            let index = |hit: [f32; 4]| (hit[1] as u32 * g.extent[0] + hit[0] as u32) as usize;
            let reflected = actual[index(obs.reflection[i])].back_color;
            let transmitted = actual[index(obs.transmission[i])].back_color;
            let fresnel = f64::from(obs.diagnostic[i][1]);
            for k in 0..3 {
                let target = f64::from(reflected[k]) * fresnel
                    + f64::from(transmitted[k])
                        * (1. - fresnel)
                        * (-f64::from(f.settings.absorption[k])
                            * f64::from(obs.transmission[i][3]))
                        .exp();
                let expected = f64::from(p.original[k])
                    + (target - f64::from(p.original[k])) * f64::from(w.water());
                if (f64::from(obs.color[i][k]) - expected).abs() > 0.0007 {
                    return Err("native water actual hit energy mismatch".into());
                }
            }
        } else if r.diagnostic[0] == 2. {
            counts[2] += 1;
        } else {
            counts[if p.material[0] == 3. {
                1
            } else if p.material[0] == 1. {
                3
            } else {
                4
            }] += 1;
            if obs.color[i].map(f32::to_bits) != p.original.map(f32::to_bits)
                || obs.reflection[i] != [0.; 4]
                || obs.transmission[i] != [0.; 4]
                || obs.diagnostic[i] != [0.; 4]
            {
                return Err("dry/unknown/missed native ray did not preserve original".into());
            }
        }
    }
    if counts[1] == 0
        || counts[3] == 0
        || counts[4] == 0
        || w.water() > 0. && counts[0] == 0
        || w.wetness() > 0. && counts[2] == 0
    {
        return Err(format!("water native coverage witnesses vacuous {counts:?}").into());
    }
    Ok(counts)
}
struct Run {
    receipt: lab::Receipt,
    obs: Observed,
    actual: Vec<Pixel>,
    counts: [usize; 5],
}

fn profile_matrix(
    g: &Gpu,
    pack: &gge_shader_pack::WaterOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    manifest: &[u8],
) -> R<()> {
    use profile_lab::{
        native::{Inputs, Matrix, Run as ProfileRun, Sample},
        policy::{Effect as LabEffect, Profile as LabProfile, Tier},
    };
    let mut matrix = Matrix::new(g, LabEffect::Water, 3, manifest, &[&pack.water])?;
    for profile in LabProfile::ALL {
        let mut run = ProfileRun::new(profile, LabEffect::Water)?;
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
            (3, 1, Weather::Rain),
            (4, 6, Weather::Rain),
        ] {
            let mut f = frame(seq, 1, e, t * SECOND_NS, Some(target), q, false);
            f.settings.water_strength = plan.primary.unwrap();
            f.settings.wetness_strength = plan.secondary.unwrap();
            p.draw(f.weather.geometry)?;
            let src = p.loan()?;
            let native = p.observe()?;
            let actual = src.observe(g)?;
            let before = lab.count();
            let receipt = lab.render(true, f, &src)?;
            let w = receipt.work().ok_or("active native profile bypassed")?;
            if w.frame().settings.water_strength != plan.primary.unwrap()
                || w.frame().settings.wetness_strength != plan.secondary.unwrap()
            {
                return Err("actual profile Work settings disagree".into());
            }
            let obs = lab.observe(&receipt)?;
            if lab::qualified_chart(f.weather.geometry, &native) != actual {
                return Err("profile actual water chart mismatch".into());
            }
            validate(w, &obs, &actual)?;
            let mut inputs = Inputs::from_geometry(f.weather.geometry, &native)?;
            let original: Vec<_> = actual.iter().map(|p| p.original).collect();
            inputs.scalar(
                "surface-depth",
                &actual.iter().map(|p| p.depth).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "surface-normal",
                &actual.iter().map(|p| p.normal).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "material",
                &actual.iter().map(|p| p.material).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "diffuse",
                &actual.iter().map(|p| p.diffuse).collect::<Vec<_>>(),
            )?;
            inputs.scalar(
                "background-depth",
                &actual.iter().map(|p| p.back_depth).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "background-normal",
                &actual.iter().map(|p| p.back_normal).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "background-color",
                &actual.iter().map(|p| p.back_color).collect::<Vec<_>>(),
            )?;

            let expected_water = plan.primary.unwrap();
            let expected_wet = if seq == 4 {
                0.5 * water::weather_wetness(Weather::Rain) * plan.secondary.unwrap()
            } else {
                0.
            };
            let wire = w.constants();
            if w.water().to_bits() != expected_water.to_bits()
                || w.wetness().to_bits() != expected_wet.to_bits()
                || u32::from_le_bytes(wire[24..28].try_into().unwrap()) != expected_water.to_bits()
                || u32::from_le_bytes(wire[28..32].try_into().unwrap()) != expected_wet.to_bits()
            {
                return Err(
                    "actual profile water/wetness wire differs from known owner transition".into(),
                );
            }
            run.record(Sample {
                source: inputs,
                original: &original,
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
fn run(g: &Gpu, p: &mut Provider<'_>, lab: &mut Lab<'_>, f: Frame) -> R<Run> {
    run_capture(g, p, lab, f, None)
}
fn run_capture(
    g: &Gpu,
    p: &mut Provider<'_>,
    lab: &mut Lab<'_>,
    f: Frame,
    capture: Option<(&Path, &[u8], &gge_shader_pack::WaterOwnedPack)>,
) -> R<Run> {
    p.draw(f.weather.geometry)?;
    let source = p.loan()?;
    let native = p.observe()?;
    let actual = source.observe(g)?;
    let expected = lab::qualified_chart(f.weather.geometry, &native);
    if expected != actual
        || native.motion.len() != actual.len()
        || native.ambient.len() != actual.len()
        || native.truth.len() != actual.len()
    {
        return Err("actual authored distinct water/background input chart mismatch".into());
    }
    let receipt = lab.render(true, f, &source)?;
    let w = receipt.work().ok_or("expected active water/wetness")?;
    let obs = lab.observe(&receipt)?;
    let counts = validate(w, &obs, &actual)?;
    if visual_evidence::enabled()
        && let Some((dir, manifest, pack)) = capture
    {
        let before: Vec<_> = actual.iter().map(|p| p.original).collect();
        let wire = w.constants();
        visual_evidence::capture(
            g,
            Capture {
                case: Case {
                    effect: Effect::Water,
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
                programs: &[&pack.water],
                wires: &[Wire {
                    program: "water_wetness_cs",
                    slot: 0,
                    bytes: &wire,
                }],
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
fn actual_owned_water_fxc_warp_dual_visible_rays_and_rain_shore_dry() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    build(&a, &compiler, &root.join("water"));
    build(&b, &compiler, &root.join("water"));
    let pack = verify_water_owned_bundle(&a).unwrap();
    let second = verify_water_owned_bundle(&b).unwrap();
    assert_eq!(pack.water, second.water);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::LitWater).is_err());
    reflect(
        &pack.water,
        Some((
            "WaterWetness",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("Optics", D3D_SVT_FLOAT),
                ("Absorption", D3D_SVT_FLOAT),
                ("SunDirection", D3D_SVT_FLOAT),
                ("SunRadiance", D3D_SVT_FLOAT),
                ("ExtentSteps", D3D_SVT_UINT),
            ],
        )),
        &[
            "Original",
            "SurfaceDepth",
            "SurfaceNormal",
            "OwnedMaterial",
            "OwnedDiffuse",
            "BackgroundDepth",
            "BackgroundNormal",
            "BackgroundColor",
        ],
        &[
            "WaterColor",
            "ReflectionHit",
            "TransmissionHit",
            "Diagnostic",
        ],
    );
    let surface_pack = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    let g = Gpu::warp().unwrap();
    profile_matrix(&g, &pack, &surface_pack, &manifest).unwrap();
    let other = Gpu::warp().unwrap();
    assert_ne!(gpu::id(&g.device).unwrap(), gpu::id(&other.device).unwrap());
    let first = frame(
        1,
        1,
        scene::EXTENT,
        0,
        Some(Weather::Clear),
        Quality::High,
        false,
    );
    let mut p_other = Provider::new(&other, &surface_pack).unwrap();
    p_other.draw(first.weather.geometry).unwrap();
    let src_other = p_other.loan().unwrap();
    let other_bytes = other.floats(src_other.base()).unwrap();
    let mut lab = Lab::new(&g, &pack);
    assert!(lab.render(false, first, &src_other).is_err());
    assert!(lab.render(true, first, &src_other).is_err());
    assert!(!lab.owner_bound() && !lab.allocated() && lab.count() == 0);
    assert_eq!(other.floats(src_other.base()).unwrap(), other_bytes);
    let mut p = Provider::new(&g, &surface_pack).unwrap();
    let current = run(&g, &mut p, &mut lab, first).unwrap();
    assert_eq!(lab.count(), 1);
    let mut bad = p.loan().unwrap();
    bad.spoof_material_for_fixture();
    assert!(lab.render(true, first, &bad).is_err());
    assert_eq!(lab.observe(&current.receipt).unwrap(), current.obs);
    drop(bad);
    let next = frame(
        2,
        1,
        scene::EXTENT,
        SECOND_NS,
        Some(Weather::Rain),
        Quality::High,
        false,
    );
    p.draw(next.weather.geometry).unwrap();
    let mut bad = p.loan().unwrap();
    bad.spoof_material_for_fixture();
    lab.sentinel().unwrap();
    assert!(lab.render(true, next, &bad).is_err());
    drop(bad);
    assert_eq!(lab.count(), 1);
    assert!(lab.sentinel_retained().unwrap());
    assert!(lab.observe(&current.receipt).is_err());
    let fresh = run(
        &g,
        &mut p,
        &mut lab,
        frame(
            3,
            1,
            scene::EXTENT,
            2 * SECOND_NS,
            Some(Weather::Storm),
            Quality::High,
            false,
        ),
    )
    .unwrap();
    assert_eq!(fresh.receipt.work().unwrap().wetness(), 1.);
    let source = p.loan().unwrap();
    let mut retag = fresh.receipt.work().unwrap().frame();
    retag.weather.geometry.origin[0] += 0.125;
    assert!(lab.render(true, retag, &source).is_err());
    assert_eq!(lab.observe(&fresh.receipt).unwrap(), fresh.obs);
    drop(source);
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let mut p = Provider::new(&g, &surface_pack).unwrap();
        let mut lab = Lab::new(&g, &pack);
        let f = |seq, t, target| frame(seq, 1, scene::EXTENT, t * SECOND_NS, target, q, false);
        let unknown = f(1, 0, None);
        p.draw(unknown.weather.geometry).unwrap();
        let source = p.loan().unwrap();
        let bytes = g.floats(source.base()).unwrap();
        let mut cold = Lab::new(&g, &pack);
        let bypass = cold.render(false, unknown, &source).unwrap();
        assert!(bypass.work().is_none() && !cold.allocated() && cold.count() == 0);
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&source.base().tex).unwrap()
        );
        let mut invalid = Lab::new(&g, &pack);
        assert!(
            invalid.render(true, unknown, &source).is_err()
                && !invalid.allocated()
                && invalid.count() == 0
        );
        assert_eq!(g.floats(source.base()).unwrap(), bytes);
        drop(source);
        let dry = run(&g, &mut p, &mut lab, f(2, 0, Some(Weather::Clear))).unwrap();
        let start_f = f(3, 1, Some(Weather::Rain));
        let mut foreign = Provider::new(&g, &surface_pack).unwrap();
        foreign.draw(start_f.weather.geometry).unwrap();
        assert!(lab.render(true, start_f, &foreign.loan().unwrap()).is_err());
        assert_eq!(lab.observe(&dry.receipt).unwrap(), dry.obs);
        assert_eq!(lab.count(), 1);
        let start = run(&g, &mut p, &mut lab, start_f).unwrap();
        assert!(!p.loan().unwrap().has_image_predecessor());
        assert_eq!(start.receipt.work().unwrap().wetness(), 0.);
        assert_eq!(start.obs, dry.obs);
        assert!(lab.observe(&dry.receipt).is_err());
        let middle_f = f(4, 6, Some(Weather::Rain));
        let mid =
            run_capture(&g, &mut p, &mut lab, middle_f, Some((&a, &manifest, &pack))).unwrap();
        assert_eq!(mid.receipt.work().unwrap().wetness(), 0.375);
        let mut changed_wet = 0;
        assert_eq!(mid.actual, dry.actual);
        for (i, src) in mid.actual.iter().enumerate() {
            if src.material[0] == 2. && mid.obs.color[i] != dry.obs.color[i] {
                changed_wet += 1;
            } else if src.material[0] != 2. {
                assert_eq!(mid.obs.color[i], dry.obs.color[i]);
            }
        }
        assert!(
            changed_wet > 0
                && mid.counts[0] > 0
                && mid.counts[1] > 0
                && mid.counts[2] > 0
                && mid.counts[3] > 0
        );
        assert!(lab.render(true, middle_f, &p.loan().unwrap()).is_err());
        assert_eq!(lab.observe(&mid.receipt).unwrap(), mid.obs);
        let mut repeat = f(5, 6, Some(Weather::Rain));
        repeat.weather.duration_ns = 80 * SECOND_NS;
        let repeated = run(&g, &mut p, &mut lab, repeat).unwrap();
        assert_eq!(repeated.receipt.work().unwrap().wetness(), 0.375);
        assert_eq!(repeated.obs, mid.obs);
        let interrupted = run(&g, &mut p, &mut lab, f(6, 6, Some(Weather::Storm))).unwrap();
        assert_eq!(interrupted.receipt.work().unwrap().wetness(), 0.375);
        assert_eq!(interrupted.obs, mid.obs);
        let end = run(&g, &mut p, &mut lab, f(7, 16, Some(Weather::Storm))).unwrap();
        assert_eq!(end.receipt.work().unwrap().wetness(), 1.);
        assert_ne!(end.obs, mid.obs);
        let mut off = f(8, 17, Some(Weather::Storm));
        p.draw(off.weather.geometry).unwrap();
        let source = p.loan().unwrap();
        let bytes = g.floats(source.base()).unwrap();
        let count = lab.count();
        lab.sentinel().unwrap();
        let bypass = lab.render(false, off, &source).unwrap();
        assert!(
            bypass.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap()
        );
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&source.base().tex).unwrap()
        );
        assert_eq!(g.floats(source.base()).unwrap(), bytes);
        assert!(lab.observe(&end.receipt).is_err());
        drop(source);
        let mut zero = f(9, 18, Some(Weather::Rain));
        zero.settings.water_strength = f32::from_bits(1);
        zero.settings.wetness_strength = 0.;
        p.draw(zero.weather.geometry).unwrap();
        let source = p.loan().unwrap();
        let bytes = g.floats(source.base()).unwrap();
        let bypass = lab.render(true, zero, &source).unwrap();
        assert!(
            bypass.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap()
        );
        assert_eq!(
            gpu::id(bypass.texture()).unwrap(),
            gpu::id(&source.base().tex).unwrap()
        );
        assert_eq!(g.floats(source.base()).unwrap(), bytes);
        drop(source);
        let after = run(&g, &mut p, &mut lab, f(10, 19, Some(Weather::Rain))).unwrap();
        assert_eq!(
            after.receipt.work().unwrap().wetness(),
            water::weather_wetness(Weather::Rain)
        );
        off = f(11, 20, Some(Weather::Rain));
        off.weather.geometry.origin = [0.1, 0.1, 0.1];
        let moved = run(&g, &mut p, &mut lab, off).unwrap();
        assert!(lab.observe(&after.receipt).is_err());
        let mut cut = f(12, 21, Some(Weather::Snow));
        cut.weather.geometry.camera_cut = true;
        let c = run(&g, &mut p, &mut lab, cut).unwrap();
        assert_eq!(
            c.receipt.work().unwrap().wetness(),
            water::weather_wetness(Weather::Snow)
        );
        assert!(lab.observe(&moved.receipt).is_err());
        let resized = run(
            &g,
            &mut p,
            &mut lab,
            frame(
                13,
                2,
                [33, 25],
                22 * SECOND_NS,
                Some(Weather::Storm),
                q,
                false,
            ),
        )
        .unwrap();
        assert_ne!(
            gpu::id(resized.receipt.texture()).unwrap(),
            gpu::id(c.receipt.texture()).unwrap()
        );
        assert!(lab.observe(&c.receipt).is_err());
        for (i, target) in Weather::ALL.into_iter().enumerate() {
            let r = run(
                &g,
                &mut p,
                &mut lab,
                frame(
                    14 + i as u64,
                    2,
                    [33, 25],
                    (23 + i as u64) * SECOND_NS,
                    Some(target),
                    q,
                    true,
                ),
            )
            .unwrap();
            assert_eq!(
                r.receipt.work().unwrap().wetness(),
                water::weather_wetness(target)
            );
        }
        // Actual requested wetness-only known clear/rain-start are parameter-only
        // anchors: preserve original/no allocation while still ramping into rain.
        let mut wet_p = Provider::new(&g, &surface_pack).unwrap();
        let mut wet_lab = Lab::new(&g, &pack);
        for (seq, t, target) in [(1, 0, Weather::Clear), (2, 1, Weather::Rain)] {
            let mut f = f(seq, t, Some(target));
            f.settings.water_strength = 0.;
            wet_p.draw(f.weather.geometry).unwrap();
            let source = wet_p.loan().unwrap();
            let bytes = g.floats(source.base()).unwrap();
            let b = wet_lab.render(true, f, &source).unwrap();
            assert!(b.work().is_none() && !wet_lab.allocated() && wet_lab.count() == 0);
            assert_eq!(
                gpu::id(b.texture()).unwrap(),
                gpu::id(&source.base().tex).unwrap()
            );
            assert_eq!(g.floats(source.base()).unwrap(), bytes);
        }
        let mut wet = f(3, 6, Some(Weather::Rain));
        wet.settings.water_strength = 0.;
        let wet = run(&g, &mut wet_p, &mut wet_lab, wet).unwrap();
        assert_eq!(wet.receipt.work().unwrap().wetness(), 0.375);
        assert_eq!(wet.counts[0], 0);
        assert!(wet.counts[2] > 0);
        let mut wrap_p = Provider::new(&g, &surface_pack).unwrap();
        let mut wrap_lab = Lab::new(&g, &pack);
        let mut pre = f(1, 0, Some(Weather::Rain));
        pre.weather.solar_ns = DAY_NS - 1;
        let old = run(&g, &mut wrap_p, &mut wrap_lab, pre).unwrap();
        let mut post = f(2, 0, Some(Weather::Rain));
        post.weather.geometry.clock_ns = 1;
        post.weather.solar_ns = 0;
        let new = run(&g, &mut wrap_p, &mut wrap_lab, post).unwrap();
        assert_eq!(old.obs, new.obs);
        lab.defence(resized.receipt.work().unwrap(), &resized.actual)
            .unwrap();
        writeln!(std::io::stdout().lock(),"PASS owned water driver=warp adapter={:?} feature_level={:#x} quality={q:?} actual_dual_hit={} rejected_water={} wettable={} dry={} unknown={} matched_rain_changed={} dispatches={} zero_anchor_no_dispatch=true GPU_timing=not_measured GTA=unverified manifest_sha256={}",g.adapter,g.level,mid.counts[0],mid.counts[1],mid.counts[2],mid.counts[3],mid.counts[4],changed_wet,lab.count(),gge_shader_pack::sha256_hex(&manifest)).unwrap();
    }
    g.device_ok().unwrap();
    let file = b.join(Layout::WaterOwnedLab.specs()[0].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_water_owned_bundle(&b).is_err());
    std::io::stdout().lock().flush().unwrap();
}
