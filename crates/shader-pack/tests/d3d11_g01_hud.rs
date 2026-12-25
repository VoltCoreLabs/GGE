//! Real Windows SDK FXC -> original owned HDR producer -> shipped AutoExposure neutral SDR ->
//! independent display-linear HUD compositor. No game, performance or production stage claim.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "exposure_support/diagnostic.rs"]
#[allow(dead_code)]
mod diagnostic;
#[path = "g01_support/native.rs"]
mod native;
#[path = "exposure_support/pipeline.rs"]
#[allow(dead_code)]
mod pipeline;
#[path = "g01_support/policy.rs"]
mod policy;
#[allow(dead_code)]
mod sdr_support;
use gge_shader_pack::{
    exposure::{Mode, Settings},
    preview::{FrameKey, ProducerStage},
    verify_bundle, verify_exposure_bundle,
};
use native::{Frame, HudProducer, ImmutableSource, Lab, Producer};
use policy::{SceneParams, Stamp, blend_reference, hud_chart};
use sdr_support::*;
use std::{
    env, fs,
    io::{Read, Write},
    num::NonZeroU64,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D::{Fxc::D3DReflect, *},
        Direct3D11::*,
    },
    core::Interface,
};

fn bounded(command: &mut Command) -> Output {
    const LIMIT: u64 = 128 * 1024;
    fn read<R: Read + Send + 'static>(pipe: R) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            pipe.take(LIMIT + 1)
                .read_to_end(&mut b)
                .expect("actual compiler receipt");
            b
        })
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("actual x64 SDK FXC");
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
            panic!("actual G01 FXC exceeded 120 seconds");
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
        .expect("install actual Windows SDK FXC")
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
    found.pop().expect("Windows SDK FXC required").1
}
fn compile(fxc: &Path, source: &Path, out: &Path, entry: &str) -> Vec<u8> {
    let r = bounded(
        Command::new(fxc)
            .args([
                "/nologo", "/Ges", "/WX", "/O3", "/T", "ps_5_0", "/E", entry, "/Fo",
            ])
            .arg(out)
            .arg(source),
    );
    assert!(
        r.status.success(),
        "actual FXC {entry}: {} {}",
        String::from_utf8_lossy(&r.stdout),
        String::from_utf8_lossy(&r.stderr)
    );
    let mut bytes = Vec::new();
    fs::File::open(out)
        .unwrap()
        .take(1_048_577)
        .read_to_end(&mut bytes)
        .unwrap();
    assert!((1..=1_048_576).contains(&bytes.len()));
    assert_eq!(&bytes[..4], b"DXBC");
    bytes
}
fn name(p: windows::core::PCSTR) -> String {
    assert!(!p.is_null()); // SAFETY: reflection-owned names read while reflector is live.
    unsafe { p.to_string().unwrap() }
}
fn reflect(bytes: &[u8], scene: bool) {
    let mut raw = std::ptr::null_mut();
    // SAFETY: actual compiler-returned bounded DXBC and exact reflection IID.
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
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe {
        reflection.GetDesc(&mut desc).unwrap();
    }
    assert_eq!(desc.Version, 0x0000_0050);
    let mut expected = std::collections::BTreeMap::new();
    if scene {
        assert_eq!((desc.ConstantBuffers, desc.BoundResources), (1, 1));
        let cb = unsafe { reflection.GetConstantBufferByIndex(0).expect("scene b0") };
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut bd).unwrap();
        }
        assert_eq!(
            (name(bd.Name), bd.Size, bd.Variables),
            ("SyntheticFrame".into(), 32, 2)
        );
        for (i, (field, kind)) in [("ExtentMotion", D3D_SVT_UINT), ("Lighting", D3D_SVT_FLOAT)]
            .into_iter()
            .enumerate()
        {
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
        expected.insert("SyntheticFrame", (D3D_SIT_CBUFFER, 0));
    } else {
        assert_eq!((desc.ConstantBuffers, desc.BoundResources), (0, 4));
        for (i, field) in [
            "SceneDisplay",
            "HudDisplay",
            "ResolvedExposure",
            "CurrentHdr",
        ]
        .into_iter()
        .enumerate()
        {
            expected.insert(field, (D3D_SIT_TEXTURE, i as u32));
        }
    }
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        let n = name(b.Name);
        let (kind, slot) = expected
            .remove(n.as_str())
            .expect("unexpected actual G01 binding");
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (kind, slot, 1));
        if kind == D3D_SIT_TEXTURE {
            assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
            assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        }
    }
    assert!(expected.is_empty());
}
fn stamp(frame: u64, submission: u64) -> Stamp {
    Stamp {
        frame: FrameKey {
            device_generation: NonZeroU64::MIN,
            frame_id: NonZeroU64::new(frame).unwrap(),
        },
        submission: NonZeroU64::new(submission).unwrap(),
    }
}
fn identity(t: &ID3D11Texture2D) -> windows::core::IUnknown {
    t.cast().unwrap()
}
fn close(got: [f32; 4], expected: [f64; 4]) -> R<()> {
    for (i, (&a, b)) in got.iter().zip(expected).enumerate() {
        if !a.is_finite() || (f64::from(a) - b).abs() > if i == 3 { 0. } else { 0.0005 } {
            return Err(format!("actual GPU state {got:?}, expected {expected:?}").into());
        }
    }
    Ok(())
}
#[derive(Default)]
struct Counts {
    pixels: usize,
    opaque: usize,
    transparent: usize,
    partial: usize,
    empty_scene: usize,
}
fn check_frame(
    obs: &native::Observed,
    colors: &[[f32; 4]],
    hud: &[[u8; 4]],
    expected: [f64; 4],
    bins: [u32; 256],
) -> R<Counts> {
    close(obs.state, expected)?;
    if obs.hist != bins {
        return Err("actual histogram disagrees with independent scene-only oracle".into());
    }
    if obs.scene.len() != PIXELS * 4 || obs.display.len() != PIXELS * 4 {
        return Err("incomplete G01 native image".into());
    }
    let mut counts = Counts::default();
    for (i, (&radiance, &h)) in colors.iter().zip(hud).enumerate() {
        let base: [u8; 4] = obs.scene[i * 4..(i + 1) * 4].try_into()?;
        let display: [u8; 4] = obs.display[i * 4..(i + 1) * 4].try_into()?;
        let want = diagnostic::pixel(radiance, expected);
        if base[3] != want[3]
            || base[..3]
                .iter()
                .zip(&want)
                .any(|(&a, &b)| a.abs_diff(b) > 1)
        {
            return Err(format!("scene SDR pixel{i}: {base:?} != {want:?}").into());
        }
        // Independent source-over f64 based on exact observed SDR bytes, separate from the
        // independent HDR->SDR color oracle above. Endpoint code values/alpha must be exact.
        let expected_display = blend_reference(base, h);
        let endpoint = h[3] == 0 || h[3] == 255 || base[3] == 0;
        if display[3] != expected_display[3]
            || (endpoint && display != expected_display)
            || (!endpoint
                && display[..3]
                    .iter()
                    .zip(&expected_display)
                    .any(|(&a, &b)| a.abs_diff(b) > 1))
        {
            return Err(
                format!("HUD composite pixel{i}: {display:?} != {expected_display:?}").into(),
            );
        }
        counts.pixels += 1;
        counts.opaque += usize::from(h[3] == 255);
        counts.transparent += usize::from(h[3] == 0);
        counts.partial += usize::from(!endpoint);
        counts.empty_scene += usize::from(base[3] == 0 && h[3] > 0);
    }
    Ok(counts)
}
fn run(driver: D3D_DRIVER_TYPE, scene_ps: &[u8], hud_ps: &[u8], root: &Path) -> R<()> {
    let copy = verify_bundle(&root.join("post/reference-sm5"))?;
    let exposure = verify_exposure_bundle(&root.join("post/exposure-sm5"))?;
    let g = Gpu::new(driver)?;
    let mut producer = Producer::new(&g, &copy.fullscreen_vs, scene_ps)?;
    let mut lab = Lab::new(&g, exposure, &copy.fullscreen_vs, hud_ps);
    let hud_a_bytes = hud_chart(false);
    let hud_b_bytes = hud_chart(true);
    let hud_producer = HudProducer::new(&g, &hud_a_bytes, &hud_b_bytes)?;
    // Off returns the actual existing owned HDR resource, no optional exposure/HUD allocations.
    let off_s = stamp(1, 1);
    let params = SceneParams {
        shift: 0,
        intensity: 0.03125,
    };
    let _ = producer.draw(&g, off_s, params, 0, false)?;
    let original = lab.submit(Frame {
        stamp: off_s,
        clock_ns: 0,
        cut: false,
        enabled: false,
        source: producer.loan()?,
        source_proof: None,
        hud: None,
    })?;
    if original.mode.is_some()
        || lab.allocated()
        || lab.counts() != (0, 0)
        || identity(&original.texture) != identity(&producer.source.texture)
        || native::float_pixels(&g, &original.texture)?
            != params.reference().map_err(|e| format!("{e:?}"))?
    {
        return Err("master off changed or allocated G01 output".into());
    }
    // Separate never-active owner: missing/stale HUD refuses before optional Auto/targets;
    // encoded Original likewise must not allocate a single optional post resource.
    let mut cold = Lab::new(
        &g,
        verify_exposure_bundle(&root.join("post/exposure-sm5"))?,
        &copy.fullscreen_vs,
        hud_ps,
    );
    let invalid_hud = hud_producer.loan(&g, stamp(2, 2), false)?;
    if cold
        .submit(Frame {
            stamp: off_s,
            clock_ns: 0,
            cut: false,
            enabled: true,
            source: producer.loan()?,
            source_proof: Some(producer.loan()?.proof()),
            hud: Some((invalid_hud, invalid_hud.proof())),
        })
        .is_ok()
        || cold.allocated()
        || cold.counts() != (0, 0)
    {
        return Err("cold malformed inputs allocated optional post work".into());
    }
    let s = stamp(2, 2);
    let encoded_cold = ImmutableSource::encoded(&g, s, 0, hud_b_bytes.as_flattened())?;
    let cold_original = cold.submit(Frame {
        stamp: s,
        clock_ns: 0,
        cut: false,
        enabled: true,
        source: encoded_cold.loan(),
        source_proof: Some(encoded_cold.loan().proof()),
        hud: None,
    })?;
    if cold.allocated()
        || cold.counts() != (0, 0)
        || identity(&cold_original.texture) != identity(encoded_cold.texture())
        || g.read(&cold_original.texture)? != hud_b_bytes.as_flattened()
    {
        return Err("cold encoded original allocated post resources".into());
    }
    let mut previous = None;
    let mut paired = None;
    let mut paired_hdr = None;
    let mut states = Vec::new();
    let mut total = Counts::default();
    for (serial, camera, ms, shift, intensity, variant, cut) in [
        (2, 2, 0, 0, 0.03125, false, false),
        (3, 2, 0, 0, 0.03125, true, false),
        (4, 3, 250, 1, 8., false, false),
        (5, 4, 500, 2, 8., true, false),
        (6, 5, 750, 3, 0.03125, false, false),
        (7, 6, 1000, 4, 2., true, true),
    ] {
        let s = stamp(camera, serial);
        let params = SceneParams { shift, intensity };
        let proof = producer.draw(&g, s, params, ms * 1_000_000, cut)?;
        let colors = params.reference().map_err(|e| format!("{e:?}"))?;
        let actual_hdr = native::float_pixels(&g, &producer.source.texture)?;
        if actual_hdr != colors {
            return Err("real GPU synthetic HDR differs from independent exact chart".into());
        }
        let hud = hud_producer.loan(&g, s, variant)?;
        let hp = hud.proof();
        let hud_bytes = if variant { &hud_b_bytes } else { &hud_a_bytes };
        let submitted = lab.submit(Frame {
            stamp: s,
            clock_ns: ms * 1_000_000,
            cut,
            enabled: true,
            source: producer.loan()?,
            source_proof: Some(proof),
            hud: Some((hud, hp)),
        })?;
        let mode = if serial == 2 || cut {
            Mode::Reset
        } else {
            Mode::Adapt {
                delta_seconds: if serial == 3 { 0. } else { 0.25 },
            }
        };
        if submitted.mode != Some(mode) {
            return Err(format!("unexpected exposure mode {:?}", submitted.mode).into());
        }
        let (expected, bins) = diagnostic::oracle(&colors, Settings::default(), previous, mode);
        let obs = lab.observed()?;
        let counts = check_frame(&obs, &colors, hud_bytes, expected, bins)?;
        if identity(&submitted.texture) == identity(&producer.source.texture)
            || g.read(&submitted.texture)? != obs.display
        {
            return Err("non-distinct or wrong final actual target".into());
        }
        total.pixels += counts.pixels;
        total.opaque += counts.opaque;
        total.transparent += counts.transparent;
        total.partial += counts.partial;
        total.empty_scene += counts.empty_scene;
        states.push(obs.state);
        if serial == 2 {
            paired = Some(obs);
            paired_hdr = Some(actual_hdr);
        } else if serial == 3 {
            let p = paired.as_ref().ok_or("missing paired preHUD frame")?;
            if paired_hdr.as_ref() != Some(&actual_hdr)
                || p.hist != obs.hist
                || p.state != obs.state
                || p.scene != obs.scene
                || p.display == obs.display
            {
                return Err("HUD-only change contaminated actual HDR meter/exposure/scene or final image did not change".into());
            }
        }
        previous = Some(expected);
    }
    if !(states[2][0] < states[1][0] && states[4][0] > states[3][0] && states[5][0] == states[5][1])
    {
        return Err("adaptation/reset did not follow timed camera illumination".into());
    }
    if total.opaque == 0 || total.transparent == 0 || total.partial == 0 || total.empty_scene == 0 {
        return Err("missing actual HUD color/alpha witnesses".into());
    }
    let before = lab.counts();
    let scratch = lab.observed()?;
    let s = stamp(5, 6);
    let mut fake = producer.loan()?.proof();
    fake.stamp = s;
    if lab
        .submit(Frame {
            stamp: s,
            clock_ns: 750_000_000,
            cut: false,
            enabled: true,
            source: producer.loan()?,
            source_proof: Some(fake),
            hud: Some((
                hud_producer.loan(&g, s, false)?,
                hud_producer.loan(&g, s, false)?.proof(),
            )),
        })
        .is_ok()
        || lab.counts() != before
        || lab.observed()? != scratch
    {
        return Err("late callback changed current native G01 state".into());
    }
    // Critical same-resource producer overwrite witness: serial 8 is newer than the last
    // accepted post (7), but producer already rendered serial 9. Its old stamp cannot borrow
    // the newer texture simply because the COM identity is unchanged.
    let params = SceneParams {
        shift: 5,
        intensity: 4.,
    };
    let delayed = stamp(7, 8);
    let delayed_proof = producer.draw(&g, delayed, params, 1_250_000_000, false)?;
    let s = stamp(7, 9);
    let before_retime = native::float_pixels(&g, &producer.source.texture)?;
    if producer.draw(&g, s, params, 1_250_000_001, false).is_ok()
        || producer.loan()?.proof() != delayed_proof
        || native::float_pixels(&g, &producer.source.texture)? != before_retime
    {
        return Err("producer retimed same frame".into());
    }
    let proof = producer.draw(&g, s, params, 1_250_000_000, false)?;
    let current_hud = hud_producer.loan(&g, s, false)?;
    for (time, cut) in [(1_250_000_001, false), (1_250_000_000, true)] {
        if lab
            .submit(Frame {
                stamp: s,
                clock_ns: time,
                cut,
                enabled: true,
                source: producer.loan()?,
                source_proof: Some(proof),
                hud: Some((current_hud, current_hud.proof())),
            })
            .is_ok()
            || lab.counts() != before
            || lab.observed()? != scratch
        {
            return Err("caller retimed/recut actual source loan".into());
        }
    }
    let delayed_hud = hud_producer.loan(&g, delayed, false)?;
    if lab
        .submit(Frame {
            stamp: delayed,
            clock_ns: 1_250_000_000,
            cut: false,
            enabled: true,
            source: producer.loan()?,
            source_proof: Some(delayed_proof),
            hud: Some((delayed_hud, delayed_hud.proof())),
        })
        .is_ok()
        || lab.counts() != before
        || lab.observed()? != scratch
    {
        return Err("overwritten source proof qualified newer actual backing".into());
    }
    // Newer actual source paired with stale immutable HUD stamp must also refuse before meter.
    let stale = hud_producer.loan(&g, delayed, false)?;
    if lab
        .submit(Frame {
            stamp: s,
            clock_ns: 1_250_000_000,
            cut: false,
            enabled: true,
            source: producer.loan()?,
            source_proof: Some(proof),
            hud: Some((stale, stale.proof())),
        })
        .is_ok()
        || lab.counts() != before
        || lab.observed()? != scratch
    {
        return Err("stale HUD proof touched meter or displayed pixels".into());
    }
    let s = stamp(8, 10);
    let proof = producer.draw(&g, s, params, 1_500_000_000, false)?;
    let hud = hud_producer.loan(&g, s, false)?;
    let resumed = lab.submit(Frame {
        stamp: s,
        clock_ns: 1_500_000_000,
        cut: false,
        enabled: true,
        source: producer.loan()?,
        source_proof: Some(proof),
        hud: Some((hud, hud.proof())),
    })?;
    if resumed.mode != Some(Mode::Reset) {
        return Err("unqualified HUD retained prior exposure".into());
    }
    let (want, bins) = diagnostic::oracle(
        &params.reference().map_err(|e| format!("{e:?}"))?,
        Settings::default(),
        None,
        Mode::Reset,
    );
    check_frame(
        &lab.observed()?,
        &params.reference().map_err(|e| format!("{e:?}"))?,
        &hud_a_bytes,
        want,
        bins,
    )?;
    let before = lab.counts();
    let scratch = lab.observed()?;
    let s = stamp(9, 11);
    let proof = producer.draw(&g, s, params, 1_750_000_000, false)?;
    let hud = hud_producer.loan(&g, s, false)?;
    let mut bad = hud.proof();
    bad.stage = policy::HudStage::UnknownOrSceneLinear;
    if lab
        .submit(Frame {
            stamp: s,
            clock_ns: 1_750_000_000,
            cut: false,
            enabled: true,
            source: producer.loan()?,
            source_proof: Some(proof),
            hud: Some((hud, bad)),
        })
        .is_ok()
        || lab.counts() != before
        || lab.observed()? != scratch
    {
        return Err("malformed HUD stage was metered or displayed".into());
    }
    // Actual synthetic mixed HDR pixels (bright UI-like block burned into color) deliberately
    // carry unknown/post-HUD stage. They cannot be treated as a scene-linear pre-UI producer.
    let mut mixed_pixels = params.reference().map_err(|e| format!("{e:?}"))?;
    mixed_pixels[0] = [64., 64., 64., 1.];
    mixed_pixels[1] = [64., 0., 0., 1.];
    for (serial, spoof) in [(12, false), (13, true)] {
        let s = stamp(10, serial);
        let mixed = ImmutableSource::mixed_hdr(&g, s, 2_000_000_000, &mixed_pixels)?;
        let mut p = mixed.loan().proof();
        if spoof {
            p.stage = ProducerStage::OwnedPreUiSceneLinearRec709;
        }
        let hud = hud_producer.loan(&g, s, false)?;
        if lab
            .submit(Frame {
                stamp: s,
                clock_ns: 2_000_000_000,
                cut: false,
                enabled: true,
                source: mixed.loan(),
                source_proof: Some(p),
                hud: Some((hud, hud.proof())),
            })
            .is_ok()
            || lab.counts() != before
            || lab.observed()? != scratch
        {
            return Err("mixed/unknown HDR was metered or displayed".into());
        }
    }
    // Already display-referred content (even with optional stale HUD) must be returned untouched.
    let s = stamp(11, 14);
    let encoded = ImmutableSource::encoded(&g, s, 2_250_000_000, hud_b_bytes.as_flattened())?;
    let stale = hud_producer.loan(&g, stamp(6, 7), false)?;
    let out = lab.submit(Frame {
        stamp: s,
        clock_ns: 2_250_000_000,
        cut: false,
        enabled: true,
        source: encoded.loan(),
        source_proof: Some(encoded.loan().proof()),
        hud: Some((stale, stale.proof())),
    })?;
    if out.mode.is_some()
        || identity(&out.texture) != identity(encoded.texture())
        || g.read(&out.texture)? != hud_b_bytes.as_flattened()
        || lab.observed()? != scratch
        || lab.counts() != before
    {
        return Err("display-referred original underwent second transform/HUD composition".into());
    }
    let s = stamp(12, 15);
    let _ = producer.draw(&g, s, params, 2_500_000_000, false)?;
    let off = lab.submit(Frame {
        stamp: s,
        clock_ns: 2_500_000_000,
        cut: false,
        enabled: false,
        source: producer.loan()?,
        source_proof: None,
        hud: Some((stale, stale.proof())),
    })?;
    if off.mode.is_some()
        || identity(&off.texture) != identity(&producer.source.texture)
        || lab.observed()? != scratch
        || lab.counts() != before
    {
        return Err("off path touched post scratch/state".into());
    }
    lab.defense(&producer.source, hud_producer.layer(true))?;
    let old_hdr = native::float_pixels(&g, &producer.source.texture)?;
    if producer
        .draw(
            &g,
            stamp(13, 16),
            SceneParams {
                shift: 0,
                intensity: f32::NAN,
            },
            2_750_000_000,
            false,
        )
        .is_ok()
        || producer.loan().is_ok()
        || native::float_pixels(&g, &producer.source.texture)? != old_hdr
    {
        return Err("malformed producer settings were submitted or retained source proof".into());
    }
    let line = format!(
        "PASS owned G01 driver={} adapter={:?} feature_level={:#x} checked_pixels={} exact_opaque_hud={} exact_transparent_hud={} translucent_linear={} hud_on_empty_scene={} paired_HDR_hist_EV_SDR_exact=true mixed_stale_refused=true overwritten_producer_refused=true clock_cut_retime_refused=true malformed_HUD_refused=true original_identity=true invalid_GPU_meter_HDR_refused=true native_exposure_submissions={} native_HUD_draws={} GPU_timing=deferred_to_P01.3 game_PreUI_HUD=unverified\n",
        if driver == D3D_DRIVER_TYPE_WARP {
            "warp"
        } else {
            "hardware"
        },
        g.name,
        g.fl,
        total.pixels,
        total.opaque,
        total.transparent,
        total.partial,
        total.empty_scene,
        before.0,
        before.1
    );
    let mut out = std::io::stdout().lock();
    out.write_all(line.as_bytes())?;
    out.flush()?;
    Ok(())
}
/// G01 has no sampling-tier/profile-specific knob in the current owned HDR
/// fixture; verify the exact same fixed AutoExposure + neutral SDR/HUD path
/// across four independent matched experiments. Labels do not enable product
/// presets or inject arbitrary settings.
fn fixed_profile_matrix(scene_ps: &[u8], hud_ps: &[u8], root: &Path) -> R<()> {
    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice};
    let copy = verify_bundle(&root.join("post/reference-sm5"))?;
    let copy_manifest = fs::read(root.join("post/reference-sm5/manifest.json"))?;
    let exposure_manifest = fs::read(root.join("post/exposure-sm5/manifest.json"))?;
    let g = Gpu::new(D3D_DRIVER_TYPE_WARP)?;
    let dx: IDXGIDevice = g.device.cast()?;
    let a: IDXGIAdapter1 = unsafe { dx.GetAdapter()? }.cast()?;
    let adapter = unsafe { a.GetDesc1()? };
    if adapter.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
        || unsafe { g.ctx.GetDevice()? }.cast::<windows::core::IUnknown>()?
            != g.device.cast::<windows::core::IUnknown>()?
    {
        return Err("fixed profile not actual same-device WARP".into());
    }
    let hud_a_bytes = hud_chart(false);
    let hud_b_bytes = hud_chart(true);
    let hud_producer = HudProducer::new(&g, &hud_a_bytes, &hud_b_bytes)?;
    struct Row {
        serial: u64,
        camera: u64,
        clock: u64,
        cut: bool,
        shift: u32,
        intensity: u32,
        hdr: Vec<u8>,
        hud: Vec<u8>,
        state: [u32; 4],
        hist: [u32; 256],
        scene: Vec<u8>,
        display: Vec<u8>,
        counts: (usize, usize),
        mode: Mode,
    }
    let mut matched: Vec<Row> = Vec::new();
    let mut receipts = Vec::new();
    let mut exact_programs = None;
    for label in ["natural", "performance", "balanced", "quality"] {
        let p = verify_exposure_bundle(&root.join("post/exposure-sm5"))?;
        let programs = [
            sha256_hex(&copy.fullscreen_vs),
            sha256_hex(scene_ps),
            sha256_hex(&p.histogram_cs),
            sha256_hex(&p.reset_cs),
            sha256_hex(&p.adapt_cs),
            sha256_hex(&p.preview_ps),
            sha256_hex(hud_ps),
        ];
        if let Some(expected) = &exact_programs {
            if expected != &programs {
                return Err("fixed profile program bytes changed".into());
            }
        } else {
            exact_programs = Some(programs);
        }
        let mut producer = Producer::new(&g, &copy.fullscreen_vs, scene_ps)?;
        let mut lab = Lab::new(&g, p, &copy.fullscreen_vs, hud_ps);
        let s = stamp(1, 1);
        let params = SceneParams {
            shift: 0,
            intensity: 0.03125,
        };
        producer.draw(&g, s, params, 0, false)?;
        let original = lab.submit(Frame {
            stamp: s,
            clock_ns: 0,
            cut: false,
            enabled: false,
            source: producer.loan()?,
            source_proof: None,
            hud: None,
        })?;
        if original.mode.is_some()
            || lab.allocated()
            || lab.counts() != (0, 0)
            || identity(&original.texture) != identity(&producer.source.texture)
            || g.read(&original.texture)? != g.read(&producer.source.texture)?
        {
            return Err("fixed profile off did not preserve actual original".into());
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut previous = None;
        for (serial, camera, ms, shift, intensity, variant, cut) in [
            (2, 2, 0, 0, 0.03125, false, false),
            (3, 2, 0, 0, 0.03125, true, false),
            (4, 3, 250, 1, 8., false, false),
            (5, 4, 500, 2, 2., true, true),
        ] {
            let s = stamp(camera, serial);
            let params = SceneParams { shift, intensity };
            let clock = ms * 1_000_000;
            let proof = producer.draw(&g, s, params, clock, cut)?;
            let colors = params.reference().map_err(|why| format!("{why:?}"))?;
            let hdr = native::float_pixels(&g, &producer.source.texture)?;
            if hdr
                .iter()
                .flatten()
                .map(|x| x.to_bits())
                .ne(colors.iter().flatten().map(|x| x.to_bits()))
            {
                return Err("fixed profile actual HDR chart differs".into());
            }
            let hud = hud_producer.loan(&g, s, variant)?;
            let hp = hud.proof();
            let actual_hud = g.read(&hud_producer.layer(variant).texture)?;
            let expected_hud = if variant { &hud_b_bytes } else { &hud_a_bytes };
            if actual_hud != expected_hud.as_flattened() {
                return Err("fixed profile actual HUD input differs".into());
            }
            let before = lab.counts();
            let submitted = lab.submit(Frame {
                stamp: s,
                clock_ns: clock,
                cut,
                enabled: true,
                source: producer.loan()?,
                source_proof: Some(proof),
                hud: Some((hud, hp)),
            })?;
            let expected_mode = if serial == 2 || cut {
                Mode::Reset
            } else {
                Mode::Adapt {
                    delta_seconds: if serial == 3 { 0. } else { 0.25 },
                }
            };
            if submitted.mode != Some(expected_mode) || lab.counts() != (before.0 + 1, before.1 + 1)
            {
                return Err("fixed profile actual mode/counter mismatch".into());
            }
            let (expected, bins) =
                diagnostic::oracle(&colors, Settings::default(), previous, expected_mode);
            let obs = lab.observed()?;
            let counts = check_frame(&obs, &colors, expected_hud, expected, bins)?;
            if [
                counts.opaque,
                counts.transparent,
                counts.partial,
                counts.empty_scene,
            ]
            .contains(&0)
                || identity(&submitted.texture) == identity(&producer.source.texture)
                || identity(&submitted.texture) == identity(&hud_producer.layer(variant).texture)
                || g.read(&submitted.texture)? != obs.display
            {
                return Err("fixed profile actual HDR/HUD result/witness missing".into());
            }
            let row = Row {
                serial,
                camera,
                clock,
                cut,
                shift,
                intensity: intensity.to_bits(),
                hdr: hdr
                    .iter()
                    .flatten()
                    .flat_map(|x| x.to_bits().to_le_bytes())
                    .collect(),
                hud: actual_hud,
                state: obs.state.map(f32::to_bits),
                hist: obs.hist,
                scene: obs.scene,
                display: obs.display,
                counts: lab.counts(),
                mode: expected_mode,
            };
            if serial == 3 {
                let old = &rows[0];
                if row.hdr != old.hdr
                    || row.hist != old.hist
                    || row.state != old.state
                    || row.scene != old.scene
                    || row.hud == old.hud
                    || row.display == old.display
                {
                    return Err("fixed profile HUD-only controls contaminated actual meter".into());
                }
            }
            if label != "natural" {
                let old = &matched[(serial - 2) as usize];
                if row.serial != old.serial
                    || row.camera != old.camera
                    || row.clock != old.clock
                    || row.cut != old.cut
                    || row.shift != old.shift
                    || row.intensity != old.intensity
                    || row.hdr != old.hdr
                    || row.hud != old.hud
                    || row.state != old.state
                    || row.hist != old.hist
                    || row.scene != old.scene
                    || row.display != old.display
                    || row.counts != old.counts
                    || row.mode != old.mode
                {
                    return Err(
                        "fixed G01 path unexpectedly differs across matched quality labels".into(),
                    );
                }
            }
            let state_bytes: Vec<_> = row.state.iter().flat_map(|v| v.to_le_bytes()).collect();
            let hist_bytes: Vec<_> = row.hist.iter().flat_map(|v| v.to_le_bytes()).collect();
            let settings = Settings::default();
            let delta = match row.mode {
                Mode::Reset => 0.,
                Mode::Adapt { delta_seconds } => delta_seconds,
            };
            let setting_words = [
                settings.middle_gray,
                settings.min_ev,
                settings.max_ev,
                0.,
                delta,
                settings.brighten_half_life_s,
                settings.darken_half_life_s,
                0.,
            ]
            .map(f32::to_bits);
            receipts.push(serde_json::json!({"scope":"owned_native_warp_g01_fixed_path_not_product","label":label,"profile_specific_controls_available":false,"tone_mapping":"existing_fixed_auto_neutral_sdr", "source_stage":"owned_pre_ui_scene_linear_rec709","hud_stage":"owned_encoded_display",
                "actual_adapter":{"software":true,"name":g.name,"vendor":adapter.VendorId,"device":adapter.DeviceId,"subsys":adapter.SubSysId,"revision":adapter.Revision,"flags":adapter.Flags,"feature_level":g.fl},
                "camera_frame":row.camera,"submission":row.serial,"clock_ns":row.clock,"cut":row.cut,"scene_shift":row.shift,"scene_intensity_bits":row.intensity,"extent":[W,H],"mode":if matches!(row.mode,Mode::Reset){"reset"}else{"adapt"},"default_exposure_setting_words":setting_words,
                "hdr_sha256":sha256_hex(&row.hdr),"hud_sha256":sha256_hex(&row.hud),"state_sha256":sha256_hex(&state_bytes),"histogram_sha256":sha256_hex(&hist_bytes),"sdr_sha256":sha256_hex(&row.scene),"display_sha256":sha256_hex(&row.display),"actual_exposure_submissions":row.counts.0,"actual_hud_draws":row.counts.1,
                "reference_manifest_sha256":sha256_hex(&copy_manifest),"exposure_manifest_sha256":sha256_hex(&exposure_manifest),"actual_program_sha256":exact_programs.as_ref().unwrap(),"timing":null,"fps":null,"physical_gpu":false,"game":false,"production_preset":false}));
            rows.push(row);
            previous = Some(expected);
        }
        if label == "natural" {
            matched = rows;
        }
        unsafe {
            g.device.GetDeviceRemovedReason()?;
        }
    }
    if receipts.len() != 16 {
        return Err("fixed G01 matched profile matrix incomplete".into());
    }
    let mut out = std::io::stdout().lock();
    for row in receipts {
        writeln!(
            out,
            "GGE_OWNED_G01_FIXED_PROFILE {}",
            serde_json::to_string(&row)?
        )?;
    }
    out.flush()?;
    Ok(())
}
#[test]
fn actual_fxc_owned_pre_hud_meter_and_display_composite_warp() {
    let temp = tempfile::tempdir().unwrap();
    let shader_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let source = shader_root.join("post");
    let fxc = fxc();
    let scene = compile(
        &fxc,
        &source.join("owned_g01_scene_ps.hlsl"),
        &temp.path().join("scene.dxbc"),
        "PSOwnedG01Scene",
    );
    let hud = compile(
        &fxc,
        &source.join("owned_hud_composite_ps.hlsl"),
        &temp.path().join("hud.dxbc"),
        "PSOwnedHudComposite",
    );
    let scene2 = compile(
        &fxc,
        &source.join("owned_g01_scene_ps.hlsl"),
        &temp.path().join("scene2.dxbc"),
        "PSOwnedG01Scene",
    );
    let hud2 = compile(
        &fxc,
        &source.join("owned_hud_composite_ps.hlsl"),
        &temp.path().join("hud2.dxbc"),
        "PSOwnedHudComposite",
    );
    assert_eq!(scene, scene2);
    assert_eq!(hud, hud2);
    reflect(&scene, true);
    reflect(&hud, false);
    run(D3D_DRIVER_TYPE_WARP, &scene, &hud, &shader_root).unwrap();
    fixed_profile_matrix(&scene, &hud, &shader_root).unwrap();
    use sha2::{Digest, Sha256};
    let hex = |bytes: &[u8]| {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    writeln!(
        std::io::stdout().lock(),
        "PASS G01 exact SDK DXBC reflection scene_sha256={} HUD_sha256={}",
        hex(&scene),
        hex(&hud)
    )
    .unwrap();
}
