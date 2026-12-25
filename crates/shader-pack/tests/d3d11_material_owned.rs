//! Genuine SDK FXC / D3D11 WARP explicit material lighting fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "material_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact native D32/MRT helper; material is one compute pass"
)]
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "material_support/lab.rs"]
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
    material::{self, Frame, Light, Pixel},
    verify_material_owned_bundle, verify_surface_motion_bundle,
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
            .args(["build-material-owned-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "material developer FXC build",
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
            .expect("unexpected actual material binding");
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
fn frame(seq: u64, generation: u64, e: [u32; 2], camera: [f32; 3], cut: bool) -> Frame {
    Frame {
        geometry: scene::frame(
            seq,
            generation,
            e,
            camera,
            seq * 10_000_000,
            ao::Quality::Low,
            cut,
        ),
        strength: 1.,
        light: Light {
            to_light: [0., 0.6, -0.8],
            direct: [2., 1.5, 1.],
            ambient: [0.3, 0.4, 0.5],
        },
    }
}
fn validate(w: material::Work, obs: &Observed, actual: &[Pixel]) -> R<[usize; 4]> {
    let f = w.frame();
    let e = f.geometry.extent;
    let n = (e[0] * e[1]) as usize;
    if [
        actual.len(),
        obs.color.len(),
        obs.direct.len(),
        obs.ambient.len(),
        obs.diagnostic.len(),
    ]
    .into_iter()
    .any(|a| a != n)
    {
        return Err("actual material extents".into());
    }
    let mut counts = [0usize; 4];
    for (i, p) in actual.iter().enumerate() {
        let r = material::evaluate(w, [i as u32 % e[0], i as u32 / e[0]], *p)
            .map_err(|why| format!("{why:?}"))?;
        compare(
            obs.color[i],
            r.color,
            0.00015,
            0.0015,
            "actual material color",
            i,
        )?;
        compare(
            obs.direct[i],
            r.direct,
            0.00015,
            0.0015,
            "actual GGX/skin direct target",
            i,
        )?;
        compare(
            obs.ambient[i],
            r.ambient,
            0.00008,
            0.0008,
            "actual known ambient target",
            i,
        )?;
        compare(
            obs.diagnostic[i],
            r.diagnostic,
            0.00008,
            0.0008,
            "actual material facing/class",
            i,
        )?;
        if obs.color[i][3].to_bits() != p.base[3].to_bits()
            || obs.diagnostic[i][0] != r.diagnostic[0] as f32
            || obs.diagnostic[i][3] != r.diagnostic[3] as f32
        {
            return Err(format!("actual alpha/class/valid {i}").into());
        }
        if r.diagnostic[3] == 1. {
            counts[r.diagnostic[0] as usize] += 1;
            // Independent composition from actual target receipt and exact
            // original owned components; all other source light remains residual.
            for k in 0..3 {
                let base = f64::from(p.base[k]);
                let delta = f64::from(w.strength())
                    * (f64::from(obs.direct[i][k]) + f64::from(obs.ambient[i][k])
                        - f64::from(p.old_direct[k])
                        - f64::from(p.old_ambient[k]));
                if (f64::from(obs.color[i][k]) - (base + delta).clamp(0., 64.)).abs() > 0.0003 {
                    return Err("actual material changed unowned residual".into());
                }
            }
            if r.diagnostic[0] == 2. && obs.ambient[i] != [0.; 4] {
                return Err("conductor invented environment specular".into());
            }
            if r.diagnostic[1] <= 0. && r.diagnostic[0] != 3. && obs.direct[i] != [0.; 4] {
                return Err("non-skin backlighting invented".into());
            }
        } else {
            counts[0] += 1;
            if obs.color[i].map(f32::to_bits) != p.base.map(f32::to_bits)
                || obs.direct[i] != [0.; 4]
                || obs.ambient[i] != [0.; 4]
                || obs.diagnostic[i] != [0.; 4]
            {
                return Err("unknown/unqualified actual material changed source".into());
            }
        }
    }
    if counts.contains(&0) {
        return Err(format!("actual material known/unknown witnesses vacuous {counts:?}").into());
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
    pack: &gge_shader_pack::MaterialOwnedPack,
    surface: &gge_shader_pack::SurfaceMotionPack,
    manifest: &[u8],
) -> R<()> {
    use profile_lab::{
        native::{Inputs, Matrix, Run as ProfileRun, Sample},
        policy::{Effect as LabEffect, Profile as LabProfile, Tier},
    };
    let mut matrix = Matrix::new(g, LabEffect::Material, 1, manifest, &[&pack.material])?;
    for profile in LabProfile::ALL {
        let mut run = ProfileRun::new(profile, LabEffect::Material)?;
        let plan = run.plan();
        if plan.tier != Tier::Fixed {
            return Err("unexpected sampled tier".into());
        }
        let mut p = Provider::new(g, surface)?;
        let mut lab = Lab::new(g, pack);
        let e = scene::EXTENT;
        {
            let seq = 2;
            let mut f = frame(seq, 1, e, [0.; 3], false);
            f.strength = plan.primary.unwrap();
            p.draw(f.geometry)?;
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
            if lab::qualified_chart(f.geometry, &native) != actual {
                return Err("profile actual material chart mismatch".into());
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
                "material",
                &actual.iter().map(|p| p.material).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "albedo",
                &actual.iter().map(|p| p.albedo).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "old-direct",
                &actual.iter().map(|p| p.old_direct).collect::<Vec<_>>(),
            )?;
            inputs.rgba(
                "old-ambient",
                &actual.iter().map(|p| p.old_ambient).collect::<Vec<_>>(),
            )?;
            inputs.rgba("skin", &actual.iter().map(|p| p.skin).collect::<Vec<_>>())?;

            let wire = w.constants();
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
    capture: Option<(&Path, &[u8], &gge_shader_pack::MaterialOwnedPack)>,
) -> R<Run> {
    p.draw(f.geometry)?;
    let source = p.loan()?;
    let native = p.observe()?;
    let actual = source.observe(g)?;
    let expected = lab::qualified_chart(f.geometry, &native);
    if expected != actual
        || native.motion.len() != actual.len()
        || native.ambient.len() != actual.len()
        || native.truth.len() != actual.len()
    {
        return Err("actual native material source chart mismatch".into());
    }
    let receipt = lab.render(true, f, &source)?;
    let w = receipt.work().ok_or("expected active material")?;
    let obs = lab.observe(&receipt)?;
    let counts = validate(w, &obs, &actual)?;
    if visual_evidence::enabled()
        && let Some((dir, manifest, pack)) = capture
    {
        let before: Vec<_> = actual.iter().map(|p| p.base).collect();
        let wire = w.constants();
        visual_evidence::capture(
            g,
            Capture {
                case: Case {
                    effect: Effect::Material,
                    quality: CaptureQuality::Reference,
                },
                geometry: f.geometry,
                prior: None,
                seed: None,
                bundle_dir: dir,
                manifest,
                programs: &[&pack.material],
                wires: &[Wire {
                    program: "material_lighting_cs",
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
fn actual_owned_material_fxc_warp_brdf_known_skin_and_untouched_source() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    build(&a, &compiler, &root.join("material"));
    build(&b, &compiler, &root.join("material"));
    let pack = verify_material_owned_bundle(&a).unwrap();
    let second = verify_material_owned_bundle(&b).unwrap();
    assert_eq!(pack.material, second.material);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::WaterOwnedLab).is_err());
    reflect(
        &pack.material,
        Some((
            "MaterialLighting",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("ToLightStrength", D3D_SVT_FLOAT),
                ("DirectRadiance", D3D_SVT_FLOAT),
                ("AmbientIrradiance", D3D_SVT_FLOAT),
                ("ExtentReserved", D3D_SVT_UINT),
            ],
        )),
        &[
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "OwnedAlbedo",
            "OwnedOldDirect",
            "OwnedOldAmbient",
            "OwnedSkinProfile",
        ],
        &[
            "MaterialColor",
            "DirectTarget",
            "AmbientTarget",
            "Diagnostic",
        ],
    );
    let surface_pack = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    let g = Gpu::warp().unwrap();
    profile_matrix(&g, &pack, &surface_pack, &manifest).unwrap();
    let other = Gpu::warp().unwrap();
    assert_ne!(gpu::id(&g.device).unwrap(), gpu::id(&other.device).unwrap());
    let first = frame(1, 1, scene::EXTENT, [0.; 3], false);
    let mut p_other = Provider::new(&other, &surface_pack).unwrap();
    p_other.draw(first.geometry).unwrap();
    let foreign = p_other.loan().unwrap();
    let bytes = other.floats(foreign.base()).unwrap();
    let mut owner = Lab::new(&g, &pack);
    assert!(owner.render(false, first, &foreign).is_err());
    assert!(owner.render(true, first, &foreign).is_err());
    assert!(!owner.owner_bound() && !owner.allocated() && owner.count() == 0);
    assert_eq!(other.floats(foreign.base()).unwrap(), bytes);
    let mut p = Provider::new(&g, &surface_pack).unwrap();
    let one = run(&g, &mut p, &mut owner, first).unwrap();
    assert_eq!(owner.count(), 1);
    let mut bad = p.loan().unwrap();
    bad.spoof_material_for_fixture();
    assert!(owner.render(true, first, &bad).is_err());
    assert_eq!(owner.observe(&one.receipt).unwrap(), one.obs);
    drop(bad);
    let next = frame(2, 1, scene::EXTENT, [0.; 3], false);
    p.draw(next.geometry).unwrap();
    let mut bad = p.loan().unwrap();
    bad.spoof_material_for_fixture();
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
        frame(3, 1, scene::EXTENT, [0.; 3], false),
    )
    .unwrap();
    assert!(fresh.counts[3] > 0);
    let source = p.loan().unwrap();
    let mut retag = fresh.receipt.work().unwrap().frame();
    retag.geometry.origin[0] = 0.1;
    assert!(owner.render(true, retag, &source).is_err());
    assert_eq!(owner.observe(&fresh.receipt).unwrap(), fresh.obs);
    drop(source);
    let mut p = Provider::new(&g, &surface_pack).unwrap();
    let mut lab = Lab::new(&g, &pack);
    p.draw(first.geometry).unwrap();
    let source = p.loan().unwrap();
    let original = g.floats(source.base()).unwrap();
    let mut invalid = first;
    invalid.light.direct[0] = f32::NAN;
    let mut cold = Lab::new(&g, &pack);
    let bypass = cold.render(false, invalid, &source).unwrap();
    assert!(bypass.work().is_none() && !cold.allocated() && cold.count() == 0);
    assert_eq!(
        gpu::id(bypass.texture()).unwrap(),
        gpu::id(&source.base().tex).unwrap()
    );
    let mut invalid_lab = Lab::new(&g, &pack);
    assert!(
        invalid_lab.render(true, invalid, &source).is_err()
            && !invalid_lab.allocated()
            && invalid_lab.count() == 0
    );
    let mut zero = first;
    zero.strength = f32::from_bits(1);
    let mut zero_lab = Lab::new(&g, &pack);
    let bypass = zero_lab.render(true, zero, &source).unwrap();
    assert!(bypass.work().is_none() && !zero_lab.allocated() && zero_lab.count() == 0);
    assert_eq!(
        gpu::id(bypass.texture()).unwrap(),
        gpu::id(&source.base().tex).unwrap()
    );
    assert_eq!(g.floats(source.base()).unwrap(), original);
    drop(source);
    let front = run_capture(
        &g,
        &mut p,
        &mut lab,
        frame(2, 1, scene::EXTENT, [0.; 3], false),
        Some((&a, &manifest, &pack)),
    )
    .unwrap();
    let next = frame(3, 1, scene::EXTENT, [0.; 3], false);
    let mut foreign = Provider::new(&g, &surface_pack).unwrap();
    foreign.draw(next.geometry).unwrap();
    assert!(lab.render(true, next, &foreign.loan().unwrap()).is_err());
    assert_eq!(lab.observe(&front.receipt).unwrap(), front.obs);
    let mut back = next;
    back.light.to_light = [0., 0., 1.];
    let back = run(&g, &mut p, &mut lab, back).unwrap();
    assert_eq!(front.actual, back.actual);
    let mut skin_backlit = 0;
    let mut non_skin_zero = 0;
    for (i, src) in back.actual.iter().enumerate() {
        if back.obs.diagnostic[i][0] == 3. && back.obs.diagnostic[i][1] < 0. {
            assert!(back.obs.direct[i][0] > back.obs.direct[i][2] && back.obs.direct[i][2] > 0.);
            skin_backlit += 1;
        } else if matches!(back.obs.diagnostic[i][0], 1. | 2.) && back.obs.diagnostic[i][1] <= 0. {
            assert_eq!(back.obs.direct[i], [0.; 4]);
            non_skin_zero += 1;
        }
        if src.material[0] == 0. {
            assert_eq!(front.obs.color[i], back.obs.color[i]);
        }
    }
    assert!(skin_backlit > 0 && non_skin_zero > 0);
    assert!(lab.observe(&front.receipt).is_err());
    let moved = run(
        &g,
        &mut p,
        &mut lab,
        frame(4, 1, scene::EXTENT, [0.1, 0.1, 0.1], false),
    )
    .unwrap();
    assert!(lab.observe(&back.receipt).is_err());
    // Actual SurfaceMotion provider has a valid predecessor, but the material
    // lab neither binds nor consumes any previous image resource.
    assert!(p.loan().unwrap().has_image_predecessor());
    let mut partial = frame(5, 1, scene::EXTENT, [0.1, 0.1, 0.1], false);
    partial.strength = 0.25;
    let partial = run(&g, &mut p, &mut lab, partial).unwrap();
    assert_eq!(partial.actual, moved.actual);
    assert_eq!(partial.obs.direct, moved.obs.direct);
    assert_eq!(partial.obs.ambient, moved.obs.ambient);
    for (i, pixel) in partial.actual.iter().enumerate() {
        for k in 0..3 {
            let full = f64::from(moved.obs.color[i][k]);
            let base = f64::from(pixel.base[k]);
            let expected = base + (full - base) * 0.25;
            assert!((f64::from(partial.obs.color[i][k]) - expected).abs() < 0.0003);
        }
    }
    let mut off = frame(6, 1, scene::EXTENT, [0.; 3], true);
    p.draw(off.geometry).unwrap();
    let source = p.loan().unwrap();
    let bytes = g.floats(source.base()).unwrap();
    let count = lab.count();
    lab.sentinel().unwrap();
    let bypass = lab.render(false, off, &source).unwrap();
    assert!(bypass.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap());
    assert_eq!(
        gpu::id(bypass.texture()).unwrap(),
        gpu::id(&source.base().tex).unwrap()
    );
    assert_eq!(g.floats(source.base()).unwrap(), bytes);
    assert!(lab.observe(&partial.receipt).is_err());
    drop(source);
    off = frame(7, 1, scene::EXTENT, [0.; 3], false);
    off.strength = 0.;
    p.draw(off.geometry).unwrap();
    let source = p.loan().unwrap();
    let bypass = lab.render(true, off, &source).unwrap();
    assert!(bypass.work().is_none() && lab.count() == count && lab.sentinel_retained().unwrap());
    assert_eq!(
        gpu::id(bypass.texture()).unwrap(),
        gpu::id(&source.base().tex).unwrap()
    );
    drop(source);
    let restored = run(
        &g,
        &mut p,
        &mut lab,
        frame(8, 1, scene::EXTENT, [0.; 3], false),
    )
    .unwrap();
    assert_eq!(restored.obs, front.obs);
    let resized = run(&g, &mut p, &mut lab, frame(9, 2, [33, 25], [0.; 3], false)).unwrap();
    assert_ne!(
        gpu::id(resized.receipt.texture()).unwrap(),
        gpu::id(restored.receipt.texture()).unwrap()
    );
    assert!(lab.observe(&restored.receipt).is_err());
    lab.defence(resized.receipt.work().unwrap(), &resized.actual)
        .unwrap();
    g.device_ok().unwrap();
    let file = b.join(Layout::MaterialOwnedLab.specs()[0].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_material_owned_bundle(&b).is_err());
    writeln!(std::io::stdout().lock(),"PASS owned material driver=warp adapter={:?} feature_level={:#x} dielectric={} conductor={} explicit_skin_surrogate={} unknown={} actual_skin_backlit={} non_skin_back_zero={} dispatches={} GPU_timing=not_measured GTA=unverified manifest_sha256={}",g.adapter,g.level,front.counts[1],front.counts[2],front.counts[3],front.counts[0],skin_backlit,non_skin_zero,lab.count(),gge_shader_pack::sha256_hex(&manifest)).unwrap();
    std::io::stdout().lock().flush().unwrap();
}
