//! Genuine SDK FXC / D3D11 WARP owned contact shadow fixture. No game/hardware/FPS claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "contact_support/chart.rs"]
mod chart;
#[path = "ao_support/gpu.rs"]
mod gpu;
#[path = "contact_support/lab.rs"]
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
    contact::{self, Frame, Layers, Quality, Settings, Surface},
    ssr::History,
    verify_contact_owned_bundle, verify_surface_motion_bundle,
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
            .args(["build-contact-owned-lab", "--fxc"])
            .arg(fxc)
            .arg("--shaders")
            .arg(source)
            .arg("--out")
            .arg(out),
        "contact developer FXC build",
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
            .expect("unexpected actual contact binding");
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
            to_light: [0., 0.6, -0.8],
            distance_m: 1.75,
            thickness_m: 0.16,
            strength: 1.,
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
        masks: &l.masks,
        direct: &l.direct,
        base: &obs.original,
    }
}
#[derive(Default)]
struct Counts {
    pixels: usize,
    hits: usize,
    miss: usize,
    refined: u64,
    admitted: usize,
    rejected: usize,
    shifted: usize,
    newly_lit: usize,
}
fn validate(
    w: contact::Work,
    o: &Observed,
    src: &producer::Observed,
    previous: Option<&Prior>,
) -> R<Counts> {
    let f = w.current();
    let e = f.geometry.extent;
    let n = e[0] as usize * e[1] as usize;
    let (m, d) = chart::chart(f);
    if [
        o.masks.len(),
        o.direct.len(),
        o.fresh.len(),
        o.hit.len(),
        o.trace_diagnostic.len(),
        o.resolved.len(),
        o.diagnostic.len(),
        o.composite.len(),
        src.ambient.len(),
    ]
    .into_iter()
    .any(|a| a != n)
        || o.masks != m
        || o.direct != d
    {
        return Err("actual contact inventory/owned source chart mismatch".into());
    }
    let s = surface(src, o);
    let l = Layers {
        shade: &o.fresh,
        hit: &o.hit,
        surface: s,
    };
    let prior = previous.map(|p| Layers {
        shade: &p.observed.resolved,
        hit: &p.observed.hit,
        surface: surface(&p.scene, &p.observed),
    });
    let mut c = Counts::default();
    let bound = f.settings.quality.steps() as f32;
    for i in 0..n {
        let px = [i as u32 % e[0], i as u32 / e[0]];
        let r =
            contact::trace(f, px, s).map_err(|why| format!("independent contact trace {why:?}"))?;
        compare(
            o.fresh[i],
            r.shade,
            0.0003,
            0.0003,
            "actual contact shade",
            i,
        )?;
        compare(o.hit[i], r.hit, 0.0002, 0.0002, "actual contact blocker", i)?;
        let d = o.trace_diagnostic[i];
        if d != r.diagnostic.map(|x| x as f32)
            || o.hit[i][..2] != [r.hit[0] as f32, r.hit[1] as f32]
            || o.hit[i][3] != r.hit[3] as f32
            || d[0] > bound
            || d[1] > 4. * d[0]
            || d[2] != o.hit[i][3]
        {
            return Err(format!("actual contact discrete/refine at {px:?}: {d:?} vs {r:?}").into());
        }
        c.refined += d[1] as u64;
        if o.hit[i][3] == 1. {
            c.hits += 1;
            let hit = o.hit[i];
            let j = hit[1] as usize * e[0] as usize + hit[0] as usize;
            if !matches!(
                src.truth[j].kind,
                scene::Kind::Contact | scene::Kind::FarOccluder
            ) || !matches!(src.truth[i].kind, scene::Kind::Wall | scene::Kind::Floor)
                || src.truth[i].kind == scene::Kind::Wall
                    && src.truth[j].kind != scene::Kind::Contact
                || o.fresh[i][0] >= 1.
            {
                return Err("unqualified actual receiver or distant foreground wall shadow".into());
            }
        } else {
            c.miss += 1;
            if o.fresh[i] != [1., 0., 0., 0.]
                || o.resolved[i] != [1., 0., 0., 0.]
                || o.composite[i] != src.original[i]
            {
                return Err("lit contact receiver not original/no resurrection".into());
            }
            if let Some(p) = previous.filter(|_| w.prior().is_some()) {
                let motion = src.motion[i];
                if motion[2] == 1. && motion[3] == 4. {
                    let uv = std::array::from_fn::<_, 2, _>(|k| {
                        ((px[k] as f32 + 0.5) / e[k] as f32) + motion[k]
                    });
                    if uv.into_iter().all(|v| (0. ..1.).contains(&v)) {
                        let j = (uv[1] * e[1] as f32) as usize * e[0] as usize
                            + (uv[0] * e[0] as f32) as usize;
                        if p.observed.hit[j][3] == 1. {
                            c.newly_lit += 1;
                        }
                    }
                }
            }
        }
        let result = contact::resolve(w, px, l, w.prior().map(|_| src.motion.as_slice()), prior)
            .map_err(|why| format!("contact f64 history {why:?}"))?;
        compare(
            o.resolved[i],
            result.shade,
            0.00025,
            0.0002,
            "actual resolved contact",
            i,
        )?;
        if o.diagnostic[i] != result.diagnostic.map(|x| x as f32) {
            return Err(format!(
                "actual contact temporal decision {px:?}: {:?} != {:?}",
                o.diagnostic[i], result.diagnostic
            )
            .into());
        }
        if o.hit[i][3] == 1. && w.prior().is_some() {
            if o.diagnostic[i][3] == 4. {
                c.admitted += 1;
                if o.diagnostic[i][1..3] != [px[0] as f32, px[1] as f32] {
                    c.shifted += 1;
                }
            } else {
                c.rejected += 1;
                if o.resolved[i] != o.fresh[i] {
                    return Err("rejected old contact changed fresh".into());
                }
            }
        }
        let color = contact::composite(src.original[i], o.direct[i], o.masks[i], o.resolved[i]);
        compare(
            o.composite[i],
            color,
            0.0003,
            0.0002,
            "actual direct-only contact composition",
            i,
        )?;
        if o.composite[i][3].to_bits() != src.original[i][3].to_bits()
            || (0..3).any(|k| f64::from(o.composite[i][k]) + 0.0003 < f64::from(src.ambient[i][k]))
        {
            return Err("contact attenuated other authored lighting or alpha".into());
        }
        c.pixels += 1;
    }
    Ok(c)
}

fn profile_matrix(
    pack: &gge_shader_pack::ContactOwnedPack,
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
        LabEffect::Contact,
        3,
        manifest,
        &[&pack.trace, &pack.temporal, &pack.composite],
    )?;
    for profile in Profile::ALL {
        let mut run = Run::new(profile, LabEffect::Contact)?;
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
                .ok_or("active profile contact unexpectedly bypassed")?;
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
            inputs.rgba("direct", &obs.direct)?;
            inputs.rgba("masks", &obs.masks)?;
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
    bundle: &gge_shader_pack::ContactOwnedPack,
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
        return Err("cold contact bypass allocated/changed source".into());
    }
    let mut cold = Lab::new(&g, bundle);
    let mut sub = f;
    sub.settings.strength = f32::from_bits(1);
    let sub_off = cold.render(true, sub, &loan, true)?;
    if sub_off.work.is_some()
        || cold.allocated()
        || cold.count() != 0
        || gpu::id(&sub_off.texture)? != gpu::id(&loan.current().original.tex)?
    {
        return Err("cold subnormal contact allocated".into());
    }
    let mut prior = None;
    let mut previous_receipt = None;
    let mut totals = Counts::default();
    let mut pair = None;
    for (seq, x, y, cut, motion, opposite, reason) in [
        (2, 0., 0., false, true, false, History::NoPrior),
        (3, 0., 0., false, true, false, History::Reproject),
        (4, 0.41, 0.06, false, true, false, History::Reproject),
        (5, 0.41, 0.06, false, true, true, History::Settings),
        (6, 0.41, 0.06, false, true, false, History::Settings),
        (7, 0.5, 0.08, true, true, false, History::Cut),
        (8, 0.5, 0.08, false, false, false, History::Motion),
        (10, 0.6, 0.08, false, true, false, History::Sequence),
    ] {
        let mut f = frame(seq, 1, e, [x, y, 0.], q, cut);
        if opposite {
            f.settings.to_light = [0., -0.6, 0.8];
        }
        producer.draw(f.geometry)?;
        let loan = producer.loan()?;
        let source = producer.observe()?;
        let receipt = lab.render(true, f, &loan, motion)?;
        let w = receipt.work.ok_or("active contact did not produce work")?;
        if w.history() != reason {
            return Err(format!("contact history {:?} != {reason:?}", w.history()).into());
        }
        let obs = lab.observe(&receipt)?;
        let counts = validate(w, &obs, &source, w.prior().and(prior.as_ref()))?;
        if let Some(old) = previous_receipt.as_ref()
            && lab.observe(old).is_ok()
        {
            return Err("old contact receipt observed new scratch".into());
        }
        if seq == 3 {
            let p = prior.as_ref().ok_or("no stationary contact")?;
            if obs.fresh != p.observed.fresh
                || obs.hit != p.observed.hit
                || obs.resolved != p.observed.resolved
            {
                return Err("stationary contact flickered".into());
            }
            let before = lab.count();
            if lab.render(true, f, &loan, true).is_ok()
                || lab.count() != before
                || lab.observe(&receipt)? != obs
            {
                return Err("stale contact changed scratch".into());
            }
        }
        if seq == 4 {
            if counts.hits == 0
                || counts.miss == 0
                || counts.admitted == 0
                || counts.shifted == 0
                || (counts.rejected == 0 && counts.newly_lit == 0)
            {
                return Err(format!("missing actual contact witnesses hits={} miss={} admitted={} rejected={} shifted={} newly_lit={}",counts.hits,counts.miss,counts.admitted,counts.rejected,counts.shifted,counts.newly_lit).into());
            }
            if visual_evidence::enabled() {
                let first = w
                    .current()
                    .trace_constants()
                    .map_err(|e| format!("visual exact current constants: {e:?}"))?;
                let temporal = w.resolve_constants();
                visual_evidence::capture(
                    &g,
                    Capture {
                        case: Case {
                            effect: Effect::Contact,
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
                                program: "contact_trace_cs",
                                slot: 0,
                                bytes: &first,
                            },
                            Wire {
                                program: "contact_temporal_cs",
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
            pair = Some((obs.fresh.clone(), obs.hit.clone()));
        }
        if seq == 5
            && (counts.hits != 0
                || obs.composite != source.original
                || obs.resolved.iter().any(|&v| v != [1., 0., 0., 0.]))
        {
            return Err("known opposite light retained contact shadow".into());
        }
        if seq == 6 {
            let (fresh, hit) = pair
                .as_ref()
                .ok_or("missing actual same-scene light pair")?;
            if obs.fresh != *fresh || obs.hit != *hit {
                return Err("restored explicit light failed exact fresh pair".into());
            }
        }
        totals.pixels += counts.pixels;
        totals.hits += counts.hits;
        totals.miss += counts.miss;
        totals.refined += counts.refined;
        totals.admitted += counts.admitted;
        totals.rejected += counts.rejected;
        totals.shifted += counts.shifted;
        totals.newly_lit += counts.newly_lit;
        prior = Some(Prior {
            observed: obs,
            scene: source,
        });
        previous_receipt = Some(receipt);
    }
    let count = lab.count();
    lab.sentinel()?;
    for (seq, enabled, tiny, invalid) in [
        (11, false, false, false),
        (12, true, true, false),
        (13, true, false, true),
    ] {
        let mut f = frame(seq, 1, e, [0.6, 0.08, 0.], q, false);
        if tiny {
            f.settings.strength = f32::from_bits(1);
        }
        if invalid {
            f.settings.to_light = [0., 0., 0.];
        }
        producer.draw(f.geometry)?;
        let loan = producer.loan()?;
        let actual = g.floats(&loan.current().original)?;
        let r = lab.render(enabled, f, &loan, true);
        if invalid {
            if r.is_ok() {
                return Err("unqualified contact light admitted".into());
            }
        } else {
            let r = r?;
            if r.work.is_some()
                || gpu::id(&r.texture)? != gpu::id(&loan.current().original.tex)?
                || g.floats(&loan.current().original)? != actual
            {
                return Err("contact bypass source mismatch".into());
            }
        }
        if lab.count() != count
            || !lab.sentinel_retained()?
            || lab.observe(previous_receipt.as_ref().unwrap()).is_ok()
        {
            return Err(
                "contact bypass/invalid changed retained scratch or labeled old result".into(),
            );
        }
    }
    let f = frame(14, 1, e, [0.6, 0.08, 0.], q, false);
    producer.draw(f.geometry)?;
    let r = lab.render(true, f, &producer.loan()?, true)?;
    if r.work.is_none_or(|w| w.prior().is_some()) {
        return Err("contact malformed attempt retained history".into());
    }
    let f = frame(15, 2, [33, 25], [0.6, 0.08, 0.], q, false);
    producer.draw(f.geometry)?;
    let now = lab.render(true, f, &producer.loan()?, true)?;
    let w = now.work.ok_or("contact resize")?;
    if w.history() != History::Generation
        || w.prior().is_some()
        || gpu::id(&now.texture)? == gpu::id(&r.texture)?
        || lab.observe(&r).is_ok()
    {
        return Err("contact resize retained previous resource/history".into());
    }
    validate(w, &lab.observe(&now)?, &producer.observe()?, None)?;
    lab.defence(f)?;
    g.device_ok()?;
    writeln!(
        std::io::stdout().lock(),
        "PASS owned contact driver=warp adapter={:?} feature_level={:#x} quality={q:?} coarse_steps={} refinement_per_crossing=4 verified_pixels={} actual_hits={} misses={} actual_refinement_samples={} prior_admitted={} prior_rejected={} shifted={} newly_lit={} direct_only=true off_original=true native_gpu_timing=not_measured GTA=unverified dispatches={}",
        g.adapter,
        g.level,
        q.steps(),
        totals.pixels,
        totals.hits,
        totals.miss,
        totals.refined,
        totals.admitted,
        totals.rejected,
        totals.shifted,
        totals.newly_lit,
        lab.count()
    )?;
    Ok(())
}
fn foreign_native_predecessor(
    bundle: &gge_shader_pack::ContactOwnedPack,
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
        return Err("contact native foreign producer test lacks distinct actual identities".into());
    }
    let old = lab.render(true, f, &ax, true)?;
    let f = frame(
        2,
        1,
        scene::EXTENT,
        [0.41, 0.06, 0.],
        Quality::Balanced,
        false,
    );
    b.draw(f.geometry)?;
    let curr = lab.render(true, f, &b.loan()?, true)?;
    let w = curr.work.ok_or("foreign valid frame should trace fresh")?;
    let obs = lab.observe(&curr)?;
    if w.history() != History::Motion
        || w.prior().is_some()
        || obs.resolved != obs.fresh
        || lab.observe(&old).is_ok()
    {
        return Err("contact reused foreign prior or old receipt".into());
    }
    let f = frame(
        3,
        1,
        scene::EXTENT,
        [0.41, 0.06, 0.],
        Quality::Balanced,
        false,
    );
    b.draw(f.geometry)?;
    let curr = lab.render(true, f, &b.loan()?, true)?;
    if curr.work.is_none_or(|w| w.history() != History::Reproject)
        || !lab.observe(&curr)?.diagnostic.iter().any(|d| d[3] == 4.)
    {
        return Err("contact exact own predecessor failed re-admission".into());
    }
    writeln!(
        std::io::stdout().lock(),
        "PASS contact native predecessor same_stamp_foreign=fresh exact_own=reproject stale_receipt=refused"
    )?;
    Ok(())
}
#[test]
fn actual_contact_fxcs_reflection_and_owned_d32_motion_warp_all_quality() {
    let scratch = tempfile::tempdir().unwrap();
    let a = scratch.path().join("a");
    let b = scratch.path().join("b");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let compiler = fxc();
    build(&a, &compiler, &root.join("contact"));
    build(&b, &compiler, &root.join("contact"));
    let p = verify_contact_owned_bundle(&a).unwrap();
    let second = verify_contact_owned_bundle(&b).unwrap();
    assert_eq!(p.trace, second.trace);
    assert_eq!(p.temporal, second.temporal);
    assert_eq!(p.composite, second.composite);
    let manifest = fs::read(a.join("manifest.json")).unwrap();
    assert_eq!(manifest, fs::read(b.join("manifest.json")).unwrap());
    assert!(gge_shader_pack::checked_programs(&a, Layout::DiffuseOwnedLab).is_err());
    reflect(
        &p.trace,
        Some((
            "ContactFrame",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("LightStrength", D3D_SVT_FLOAT),
                ("Metric", D3D_SVT_FLOAT),
                ("ExtentSteps", D3D_SVT_UINT),
            ],
        )),
        &[
            "DeviceDepth",
            "WorldNormal",
            "ReceiverCasterMask",
            "OwnedDirect",
            "LinearBase",
        ],
        &["FreshShadow", "CurrentBlocker", "TraceDiagnostic"],
    );
    reflect(
        &p.temporal,
        Some((
            "ContactResolve",
            &[
                ("Projection", D3D_SVT_FLOAT),
                ("CurrentOriginWeight", D3D_SVT_FLOAT),
                ("PreviousOrigin", D3D_SVT_FLOAT),
                ("ExtentHistory", D3D_SVT_UINT),
            ],
        )),
        &[
            "FreshShadow",
            "CurrentBlocker",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentMask",
            "MotionStatus",
            "PreviousShadow",
            "PreviousBlocker",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousMask",
        ],
        &["ResolvedShadow", "Diagnostic"],
    );
    reflect(
        &p.composite,
        None,
        &[
            "LinearBase",
            "OwnedDirect",
            "ReceiverCasterMask",
            "ResolvedShadow",
        ],
        &["Composite"],
    );
    let surface = verify_surface_motion_bundle(&root.join("scene/surface-sm5")).unwrap();
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        exercise(&p, &surface, q, &a, &manifest).unwrap();
    }
    profile_matrix(&p, &surface, &manifest).unwrap();
    foreign_native_predecessor(&p, &surface).unwrap();
    let file = b.join(Layout::ContactOwnedLab.specs()[1].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(file, bytes).unwrap();
    assert!(verify_contact_owned_bundle(&b).is_err());
    writeln!(
        std::io::stdout().lock(),
        "PASS actual contact SDK FXC reflection 3 programs exact manifest_sha256={}",
        gge_shader_pack::sha256_hex(&manifest)
    )
    .unwrap();
}
