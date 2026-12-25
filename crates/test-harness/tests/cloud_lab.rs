//! Genuine Windows SDK FXC -> exact verified temporal pack -> actual WARP harness CLI.
#![cfg(all(windows, target_arch = "x86_64"))]
use gge_shader_pack::{Layout, offline_manifest, verify_cloud_temporal_bundle};
use std::{
    env, fs,
    io::{Read, Write},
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
/// Genuine owned test process, both output pipes bounded and consumed concurrently.
fn bounded(command: &mut Command, description: &str) -> Output {
    const LIMIT: u64 = 128 * 1024;
    fn read<R: Read + Send + 'static>(pipe: R) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            pipe.take(LIMIT + 1)
                .read_to_end(&mut b)
                .expect("read child receipt");
            b
        })
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start actual cloud/FXC process");
    let out = read(child.stdout.take().unwrap());
    let err = read(child.stderr.take().unwrap());
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll owned child") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{description} exceeded 120 seconds");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = out.join().unwrap();
    let stderr = err.join().unwrap();
    assert!(
        stdout.len() <= LIMIT as usize && stderr.len() <= LIMIT as usize,
        "{description}: unbounded child receipt"
    );
    Output {
        status,
        stdout,
        stderr,
    }
}
/// Independently parse *actual* raw WARP pass receipt, not implementation serializer or labels.
fn verify_raw(stdout: &str) {
    let mut lines = stdout.lines().skip_while(|line| {
        *line
            != "frame,driver,pass,status,start_tick,end_tick,frequency_hz,elapsed_ns,native_hresult"
    });
    assert!(lines.next().is_some(), "missing exact cloud timing header");
    for pass in ["cloud_march", "cloud_temporal_resolve"] {
        for frame in [1u64, 2, 3, 4, 5, 7, 8, 9, 10, 12, 13] {
            let row: Vec<_> = lines
                .next()
                .expect("missing cloud raw pass row")
                .split(',')
                .collect();
            assert_eq!(row.len(), 9);
            assert_eq!(row[0].parse::<u64>().unwrap(), frame);
            assert_eq!(&row[1..3], &["warp", pass]);
            if [1, 8, 9].contains(&frame) {
                assert_eq!(row[3], "no_dispatch");
                assert!(row[4..].iter().all(|v| v.is_empty()));
                continue;
            }
            if row[3] == "valid" {
                let a = row[4].parse::<u64>().unwrap();
                let b = row[5].parse::<u64>().unwrap();
                let hz = row[6].parse::<u64>().unwrap();
                let ns = row[7].parse::<u128>().unwrap();
                assert!(a <= b && hz > 0);
                assert_eq!(ns, u128::from(b - a) * 1_000_000_000 / u128::from(hz));
                assert!(row[8].is_empty());
            } else {
                assert!(
                    row[4..8].iter().all(|v| v.is_empty()),
                    "unavailable row fabricated interval {row:?}"
                );
                if let Some(code) = row[3]
                    .strip_prefix("queries_init_Native(")
                    .and_then(|v| v.strip_suffix(')'))
                {
                    assert_eq!(row[8], format!("{:#010x}", code.parse::<i32>().unwrap()));
                } else if matches!(
                    row[3],
                    "abandoned_native_query_failure" | "native_queries_unavailable"
                ) {
                    let hex = row[8].strip_prefix("0x").expect("native HRESULT absent");
                    assert_eq!(hex.len(), 8);
                    u32::from_str_radix(hex, 16).unwrap();
                } else {
                    assert!(
                        matches!(
                            row[3],
                            "discarded_ClockDisjoint"
                                | "discarded_ZeroFrequency"
                                | "discarded_ReversedTicks"
                                | "submission_SkippedFull"
                                | "submission_Unavailable"
                                | "queries_init_MissingQuery"
                                | "unresolved_teardown_timeout"
                        ),
                        "unexpected raw timing status {:?}",
                        row[3]
                    );
                    assert!(row[8].is_empty());
                }
            }
        }
    }
    assert_eq!(lines.next(), Some(""), "extra/duplicate raw timing rows");
}
/// Independent bounded parser verifies the actual matched owned profile rows.
/// Not a GPU performance receipt, and no fabricated readback on the host.
fn verify_profile_rows(stdout: &str, manifest: &[u8]) {
    let lines = stdout
        .lines()
        .filter(|l| l.starts_with("GGE_CLOUD_PROFILE"))
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 24);
    let mut matched = Vec::new();
    let mut natural_output = None;
    let manifest_sha = gge_shader_pack::sha256_hex(manifest);
    let decode = |s: &str, n: usize| {
        assert_eq!(s.len(), 2 * n);
        assert!(
            s.bytes()
                .all(|x| x.is_ascii_digit() || matches!(x, b'a'..=b'f'))
        );
        (0..n)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect::<Vec<_>>()
    };
    let word = |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    for (mode, steps, factor) in [
        ("natural", 32u32, 0.625f32),
        ("performance", 16, 1.),
        ("balanced", 32, 1.),
        ("quality", 64, 1.),
    ] {
        let mode_i = match mode {
            "natural" => 0,
            "performance" => 1,
            "balanced" => 2,
            "quality" => 3,
            _ => unreachable!(),
        };
        for frame in 2u32..=4 {
            let offset = (mode_i * 3 + (frame - 2) as usize) * 2;
            let row = lines[offset].split(',').collect::<Vec<_>>();
            let wire = lines[offset + 1].split(',').collect::<Vec<_>>();
            assert_eq!(row.len(), 19);
            assert_eq!(wire.len(), 9);
            assert_eq!(&row[..2], &["GGE_CLOUD_PROFILE", mode]);
            assert_eq!(&wire[..2], &["GGE_CLOUD_PROFILE_WIRE", mode]);
            assert_eq!(row[2].parse::<u32>().unwrap(), frame);
            assert_eq!(wire[2].parse::<u32>().unwrap(), frame);
            assert_eq!(row[3].parse::<u32>().unwrap(), steps);
            assert_eq!(row[4], format!("{:08x}", factor.to_bits()));
            let adapter = row[5..11]
                .iter()
                .map(|x| x.parse::<u32>().unwrap())
                .collect::<Vec<_>>();
            assert_ne!(adapter[4] & 2, 0);
            assert!(matches!(adapter[5], 0xb000 | 0xb100));
            assert_eq!(row[11], "2");
            let counts = row[12..18]
                .iter()
                .map(|x| x.parse::<usize>().unwrap())
                .collect::<Vec<_>>();
            assert!(counts.iter().all(|&x| x <= 384));
            assert!(counts[2] > 0 && counts[3] > 0);
            if frame == 2 {
                assert_eq!(counts[0], 0);
                assert_eq!(counts[1], 0);
                assert_eq!(counts[5], 0);
            }
            if frame == 4 {
                assert!(counts.iter().all(|&x| x > 0));
            }
            for hash in [row[18], wire[3], wire[4], wire[5], wire[8]] {
                let _ = decode(hash, 32);
            }
            assert_eq!(wire[5], manifest_sha);
            let mut march = decode(wire[6], 144);
            let resolve = decode(wire[7], 112);
            assert_eq!(word(&march, 7), (0.012f32 * factor).to_bits());
            assert_eq!(
                [
                    word(&march, 28),
                    word(&march, 29),
                    word(&march, 30),
                    word(&march, 31)
                ],
                [24, 16, steps, 0x13ba_7c4d]
            );
            let (origin, time) = if frame == 4 {
                (35f32, 1f32 / 30.)
            } else {
                (0., 0.)
            };
            assert_eq!(
                [
                    word(&march, 0),
                    word(&march, 1),
                    word(&march, 2),
                    word(&march, 3)
                ],
                [origin.to_bits(), 0, 0, time.to_bits()]
            );
            assert_eq!(
                [word(&march, 12), word(&march, 14)],
                [9f32.to_bits(), (-3f32).to_bits()]
            );
            assert_eq!(
                [
                    word(&march, 32),
                    word(&march, 33),
                    word(&march, 34),
                    word(&march, 35)
                ],
                [
                    0.875f32.to_bits(),
                    0.75f32.to_bits(),
                    0.125f32.to_bits(),
                    0.09375f32.to_bits()
                ]
            );
            assert_eq!(word(&resolve, 0), origin.to_bits());
            assert_eq!(word(&resolve, 4), 0);
            assert_eq!(
                [
                    word(&resolve, 24),
                    word(&resolve, 25),
                    word(&resolve, 26),
                    word(&resolve, 27)
                ],
                [24, 16, u32::from(frame > 2), 0]
            );
            march[28..32].fill(0);
            march[120..124].fill(0);
            assert_eq!(wire[8], gge_shader_pack::sha256_hex(&march));
            let key = (
                row[18].to_owned(),
                wire[3].to_owned(),
                march,
                resolve,
                adapter,
            );
            if mode_i == 0 {
                matched.push(key);
            } else {
                assert_eq!(matched[(frame - 2) as usize], key);
            }
            if frame == 4 && mode == "natural" {
                natural_output = Some(wire[4]);
            }
            if frame == 4 && mode == "balanced" {
                assert_ne!(natural_output.unwrap(), wire[4]);
            }
        }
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
    let mut candidates: Vec<_> = fs::read_dir(root)
        .expect("install Windows SDK FXC")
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
    candidates.sort_unstable();
    candidates.pop().expect("actual x64 SDK FXC required").1
}
fn build(out: &Path, fxc: &Path) {
    fs::create_dir(out).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/cloud");
    let layout = Layout::CloudTemporalLab;
    for spec in layout.specs() {
        let r = bounded(
            Command::new(fxc)
                .args([
                    "/nologo",
                    "/Ges",
                    "/WX",
                    "/O3",
                    "/T",
                    spec.profile,
                    "/E",
                    spec.entry,
                    "/Fo",
                ])
                .arg(out.join(spec.file))
                .arg(source.join(spec.source)),
            spec.id,
        );
        assert!(
            r.status.success(),
            "actual FXC {}: {} {}",
            spec.id,
            String::from_utf8_lossy(&r.stdout),
            String::from_utf8_lossy(&r.stderr)
        );
    }
    fs::write(
        out.join("manifest.json"),
        offline_manifest(out, layout).unwrap(),
    )
    .unwrap();
}
fn name(p: windows::core::PCSTR) -> String {
    assert!(!p.is_null()); // SAFETY: reflection-owned NUL-terminated names, used before parent drops.
    unsafe { p.to_string().unwrap() }
}
fn reflection(bytes: &[u8], cb_name: &str, fields: &[&str], srvs: &[&str], uavs: &[&str]) {
    let mut raw = std::ptr::null_mut();
    // SAFETY: actual SDK-built DXBC bytes and precisely requested ID3D11ShaderReflection IID.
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
    assert_eq!(desc.ConstantBuffers, 1);
    assert_eq!(desc.BoundResources, 1 + (srvs.len() + uavs.len()) as u32);
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!((x, y, z), (8, 8, 1));
    let cb = unsafe { r.GetConstantBufferByIndex(0).expect("b0") };
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut bd).unwrap();
    }
    assert_eq!(name(bd.Name), cb_name);
    assert_eq!(bd.Size, fields.len() as u32 * 16);
    assert_eq!(bd.Variables, fields.len() as u32);
    for (i, &field) in fields.iter().enumerate() {
        let v = unsafe { cb.GetVariableByIndex(i as u32).unwrap() };
        let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe {
            v.GetDesc(&mut vd).unwrap();
        }
        assert_eq!(name(vd.Name), field);
        assert_eq!((vd.StartOffset, vd.Size), (i as u32 * 16, 16));
        let ty = unsafe { v.GetType().expect("reflected field type") };
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        unsafe {
            ty.GetDesc(&mut td).unwrap();
        }
        let expected = if matches!(field, "ExtentStepsSeed" | "ExtentHistory") {
            D3D_SVT_UINT
        } else {
            D3D_SVT_FLOAT
        };
        assert_eq!(
            (
                td.Class,
                td.Type,
                td.Rows,
                td.Columns,
                td.Elements,
                td.Members
            ),
            (D3D_SVC_VECTOR, expected, 1, 4, 0, 0)
        );
    }
    let mut expected = std::collections::BTreeMap::new();
    expected.insert(cb_name, (D3D_SIT_CBUFFER, 0));
    for (i, &s) in srvs.iter().enumerate() {
        expected.insert(s, (D3D_SIT_TEXTURE, i as u32));
    }
    for (i, &s) in uavs.iter().enumerate() {
        expected.insert(s, (D3D_SIT_UAV_RWTYPED, i as u32));
    }
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        let n = name(b.Name);
        let (kind, slot) = expected
            .remove(n.as_str())
            .expect("unexpected reflected binding");
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (kind, slot, 1));
        if kind != D3D_SIT_CBUFFER {
            assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
            assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        }
    }
    assert!(expected.is_empty());
}
#[test]
fn actual_fxc_reflection_warp_temporal_and_native_cli_refusal() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    let fxc = fxc();
    build(&a, &fxc);
    build(&b, &fxc);
    let pack = verify_cloud_temporal_bundle(&a).unwrap();
    let second = verify_cloud_temporal_bundle(&b).unwrap();
    assert_eq!(pack.march, second.march);
    assert_eq!(pack.resolve, second.resolve);
    assert_eq!(pack.manifest, second.manifest);
    assert!(gge_shader_pack::checked_programs(&a, Layout::CloudWeatherReference).is_err());
    reflection(
        &pack.march,
        "CloudReference",
        &[
            "OriginTime",
            "BoxMinExtinction",
            "BoxMaxVariation",
            "WindScale",
            "SunDirectionG",
            "SunRadiance",
            "Ambient",
            "ExtentStepsSeed",
            "WeatherShape",
        ],
        &["Background", "RayDepth"],
        &["Composite", "ScatterT", "CloudGeometry"],
    );
    reflection(
        &pack.resolve,
        "CloudTemporalResolve",
        &[
            "CurrentOrigin",
            "PreviousOriginTanX",
            "PreviousRightTanY",
            "PreviousUpWeight",
            "PreviousForward",
            "BackAdvection",
            "ExtentHistory",
        ],
        &[
            "Background",
            "RayDepth",
            "CurrentScatterT",
            "CurrentGeometry",
            "PreviousScatterT",
            "PreviousGeometry",
        ],
        &["Composite", "ResolvedScatterT", "Diagnostic"],
    );
    let run = |bundle: &Path, quality: &str| {
        bounded(
            Command::new(env!("CARGO_BIN_EXE_gge-test-harness"))
                .args([
                    "--warp",
                    "--cloud-lab",
                    "--cloud-quality",
                    quality,
                    "--cloud-bundle",
                ])
                .arg(bundle),
            "native cloud CLI",
        )
    };
    for (quality, steps) in [("low", 16), ("balanced", 32), ("high", 64)] {
        let r = run(&a, quality);
        let stdout = String::from_utf8_lossy(&r.stdout);
        assert!(
            r.status.success(),
            "{}\n{stdout}",
            String::from_utf8_lossy(&r.stderr)
        );
        let line = stdout
            .lines()
            .find(|line| line.starts_with("PASS cloud-lab pixels="))
            .expect("native fixture receipt");
        for id in [
            "actual_shifted_history_pixels",
            "changed_history_pixels",
            "opaque_pixels",
            "prior_rejected_pixels",
            "revealed_sky_pixels",
        ] {
            let prefix = format!("{id}=");
            let count = line
                .split_whitespace()
                .find_map(|s| s.strip_prefix(&prefix))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            assert!(count > 0, "missing actual {id}");
        }
        assert!(line.contains("stale=refused") && line.contains("precision_empty=original"));
        verify_raw(&stdout);
        if quality == "balanced" {
            verify_profile_rows(&stdout, &pack.manifest);
        } else {
            assert!(!stdout.contains("GGE_CLOUD_PROFILE"));
        }
        // Bypass libtest output capture for the already validated *actual* child receipt.
        let mut out = std::io::stdout().lock();
        out.write_all(&r.stdout).unwrap();
        out.flush().unwrap();
        assert!(stdout.contains("PASS owned cloud driver=warp"));
        assert!(stdout.contains(&format!("quality_steps={steps}")));
        assert!(stdout.contains("cloud_march") && stdout.contains("cloud_temporal_resolve"));
        assert!(stdout.contains("PASS cloud-resolve-defence"));
    }
    // Exact bytes must fail closed if one byte is tampered (never run tampered programs).
    let path = b.join(Layout::CloudTemporalLab.specs()[1].file);
    let mut corrupt = fs::read(&path).unwrap();
    corrupt[0] ^= 1;
    fs::write(path, corrupt).unwrap();
    let rejected = run(&b, "balanced");
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("cloud bundle refused"));
    assert!(rejected.stdout.is_empty());
}
