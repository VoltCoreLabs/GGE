//! Development-only Microsoft FXC and actual owned D3D11 WARP readback, not a game path.
#![cfg(all(windows, target_arch = "x86_64"))]
mod cloud_support;
mod weather_support;
// Other pass helpers in this shared module belong to the existing SDR/WARP fixtures.
#[allow(dead_code)]
mod sdr_support;
use cloud_support::*;
use gge_shader_pack::{
    Layout, checked_programs,
    cloud::{
        self, Action, MAX_DISTANCE, Ray, Settings,
        weather::{self, Blend, Profile},
    },
};
use sdr_support::*;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::tempdir;
use windows::{
    Win32::Graphics::{Direct3D::D3D_DRIVER_TYPE_WARP, Direct3D11::*},
    core::Interface,
};

type Image = Vec<[f32; 4]>;

fn sdk_fxc() -> PathBuf {
    if let Some(path) = env::var_os("GGE_FXC") {
        let path = PathBuf::from(path);
        assert!(path.is_absolute() && path.is_file(), "invalid GGE_FXC");
        return path;
    }
    let bin = PathBuf::from(env::var_os("ProgramFiles(x86)").expect("ProgramFiles(x86)"))
        .join("Windows Kits/10/bin");
    let mut kits: Vec<_> = fs::read_dir(bin)
        .expect("install the x64 SDK FXC")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let version: Vec<u32> = name
                .to_str()?
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let fxc = entry.path().join("x64/fxc.exe");
            (version.len() == 4 && fxc.is_file()).then_some((version, fxc))
        })
        .collect();
    kits.sort_unstable();
    kits.pop().expect("install x64 SDK FXC or set GGE_FXC").1
}
fn build(fxc: &Path, out: &Path, command: &str) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/cloud");
    let output = Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
        .arg(command)
        .arg("--fxc")
        .arg(fxc)
        .arg("--shaders")
        .arg(source)
        .arg("--out")
        .arg(out)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "FXC/bundle build: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Lab<'a> {
    g: &'a Gpu,
    shader: ID3D11ComputeShader,
    source: ID3D11Texture2D,
    ray_tex: ID3D11Texture2D,
    output: ID3D11Texture2D,
    diagnostic: ID3D11Texture2D,
    srv: [ID3D11ShaderResourceView; 2],
    uav: [ID3D11UnorderedAccessView; 2],
    // Only the explicit instrumented weather fixture owns the extra UAV.
    detail_counts: Option<(ID3D11Texture2D, ID3D11UnorderedAccessView)>,
    dispatches: u32,
}

impl<'a> Lab<'a> {
    fn new(g: &'a Gpu, shader: &[u8], colors: &[[f32; 4]], rays: &[Ray]) -> R<Self> {
        Self::new_inner(g, shader, colors, rays, false)
    }

    fn new_inner(
        g: &'a Gpu,
        shader: &[u8],
        colors: &[[f32; 4]],
        rays: &[Ray],
        count_detail: bool,
    ) -> R<Self> {
        assert_eq!(colors.len(), PIXELS);
        assert_eq!(rays.len(), PIXELS);
        let ray_pixels: Vec<[f32; 4]> = rays
            .iter()
            .map(|r| {
                [
                    r.direction[0],
                    r.direction[1],
                    r.direction[2],
                    r.opaque_distance,
                ]
            })
            .collect();
        let source = g.tex(
            HDR,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            Some(&bytes(colors.as_flattened())),
        )?;
        let ray_tex = g.tex(
            HDR,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            Some(&bytes(ray_pixels.as_flattened())),
        )?;
        let output = g.tex(HDR, D3D11_BIND_UNORDERED_ACCESS.0 as u32, None)?;
        let diagnostic = g.tex(HDR, D3D11_BIND_UNORDERED_ACCESS.0 as u32, None)?;
        let srv = [g.srv(&source)?, g.srv(&ray_tex)?];
        let mut u = None;
        let mut v = None;
        let mut cs = None;
        // SAFETY: fixed typed R32G32B32A32_FLOAT single-mip private allocations on this device;
        // the bytecode came from the verified developer pack and remains live through creation.
        unsafe {
            g.device
                .CreateUnorderedAccessView(&output, None, Some(&mut u))?;
            g.device
                .CreateUnorderedAccessView(&diagnostic, None, Some(&mut v))?;
            g.device.CreateComputeShader(shader, None, Some(&mut cs))?;
        }
        let uav = [take(u, "output UAV")?, take(v, "diagnostic UAV")?];
        assert!(source.as_raw() != output.as_raw());
        assert!(output.as_raw() != diagnostic.as_raw());
        let detail_counts = if count_detail {
            let texture = g.tex(HDR, D3D11_BIND_UNORDERED_ACCESS.0 as u32, None)?;
            let mut view = None;
            // SAFETY: private matching one-mip F4 texture, only this diagnostic shader uses u2.
            unsafe {
                g.device
                    .CreateUnorderedAccessView(&texture, None, Some(&mut view))?
            };
            assert_ne!(texture.as_raw(), output.as_raw());
            assert_ne!(texture.as_raw(), diagnostic.as_raw());
            assert_ne!(texture.as_raw(), source.as_raw());
            assert_ne!(texture.as_raw(), ray_tex.as_raw());
            Some((texture, take(view, "detail counts UAV")?))
        } else {
            None
        };
        Ok(Self {
            g,
            shader: take(cs, "cloud CS")?,
            source,
            ray_tex,
            output,
            diagnostic,
            srv,
            uav,
            detail_counts,
            dispatches: 0,
        })
    }

    fn sentinel(&self) {
        // SAFETY: only private, distinct UAVs; deliberately outside the off/dispatch path.
        unsafe {
            self.g
                .ctx
                .ClearUnorderedAccessViewFloat(&self.uav[0], &[7., 8., 9., 0.5]);
            self.g
                .ctx
                .ClearUnorderedAccessViewFloat(&self.uav[1], &[11., 12., 13., 0.25]);
        }
    }

    /// Caller has the actual native objects, not arbitrary logical evidence. Disabled returns
    /// the existing source COM object and never allocates a constant buffer or binds any state.
    fn submit(&mut self, enabled: bool, params: Settings) -> R<ID3D11Texture2D> {
        let action = cloud::select(
            enabled,
            params,
            Gpu::view(&self.source),
            Gpu::view(&self.ray_tex),
            Gpu::view(&self.output),
            Gpu::view(&self.diagnostic),
        )
        .map_err(|e| format!("cloud lab contract: {e:?}"))?;
        self.submit_action(action, || {
            Ok(params
                .constants([W, H])
                .map_err(|e| format!("cloud b0: {e:?}"))?)
        })
    }

    fn submit_weather(&mut self, enabled: bool, params: weather::Parameters) -> R<ID3D11Texture2D> {
        let action = weather::select(
            enabled,
            params,
            Gpu::view(&self.source),
            Gpu::view(&self.ray_tex),
            Gpu::view(&self.output),
            Gpu::view(&self.diagnostic),
        )
        .map_err(|e| format!("weather lab contract: {e:?}"))?;
        self.submit_action(action, || {
            Ok(params
                .constants([W, H])
                .map_err(|e| format!("weather b0: {e:?}"))?)
        })
    }

    fn submit_action<const N: usize>(
        &mut self,
        action: Action,
        constants: impl FnOnce() -> R<[u8; N]>,
    ) -> R<ID3D11Texture2D> {
        let Action::Dispatch { groups } = action else {
            return Ok(self.source.clone());
        };
        self.dispatch_wire(groups, &constants()?)
    }

    // Also used by explicit malformed-b0 shader defence fixtures with the same owned views.
    fn dispatch_wire(&mut self, groups: [u32; 3], constants: &[u8]) -> R<ID3D11Texture2D> {
        let cb = self.g.buf(D3D11_BIND_CONSTANT_BUFFER, constants)?;
        let srvs = [Some(self.srv[0].clone()), Some(self.srv[1].clone())];
        let uavs = [
            Some(self.uav[0].clone()),
            Some(self.uav[1].clone()),
            self.detail_counts.as_ref().map(|(_, view)| view.clone()),
        ];
        let uav_count = if self.detail_counts.is_some() { 3 } else { 2 };
        // SAFETY: the dedicated context and distinct private identities are owned by this lab.
        // Only the explicit diagnostic variant binds u2; ordinary ABI and all unbinds stay exact.
        unsafe {
            self.g.ctx.CSSetShader(&self.shader, None);
            self.g.ctx.CSSetConstantBuffers(0, Some(&[Some(cb)]));
            self.g.ctx.CSSetShaderResources(0, Some(&srvs));
            self.g
                .ctx
                .CSSetUnorderedAccessViews(0, uav_count, Some(uavs.as_ptr()), None);
            self.g.ctx.Dispatch(groups[0], groups[1], groups[2]);
            self.g.ctx.CSSetUnorderedAccessViews(
                0,
                uav_count,
                Some([None, None, None].as_ptr()),
                None,
            );
            self.g.ctx.CSSetShaderResources(0, Some(&[None, None]));
            self.g.ctx.CSSetConstantBuffers(0, Some(&[None]));
            self.g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
        }
        self.dispatches += 1;
        Ok(self.output.clone())
    }

    fn read(&self) -> R<(Image, Image)> {
        let read_pixels = |t: &ID3D11Texture2D| -> R<Image> {
            let bytes = self.g.read(t)?;
            assert_eq!(bytes.len(), PIXELS * 16);
            Ok(bytes
                .as_chunks::<16>()
                .0
                .iter()
                .map(|b| {
                    std::array::from_fn(|i| {
                        f32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap())
                    })
                })
                .collect())
        };
        Ok((read_pixels(&self.output)?, read_pixels(&self.diagnostic)?))
    }

    fn check(&mut self, params: Settings, colors: &[[f32; 4]], rays: &[Ray]) -> R<Image> {
        let result = self.submit(true, params)?;
        assert_eq!(result.as_raw(), self.output.as_raw());
        self.check_pixels(colors, rays, |ray, source| {
            cloud::reference(params, ray, source)
        })
    }

    fn check_weather(
        &mut self,
        params: weather::Parameters,
        colors: &[[f32; 4]],
        rays: &[Ray],
    ) -> R<Image> {
        let result = self.submit_weather(true, params)?;
        assert_eq!(result.as_raw(), self.output.as_raw());
        self.check_pixels(colors, rays, |ray, source| {
            weather::reference(params, ray, source)
        })
    }

    fn check_pixels(
        &self,
        colors: &[[f32; 4]],
        rays: &[Ray],
        oracle: impl Fn(Ray, [f32; 4]) -> Result<cloud::Sample, cloud::Refusal>,
    ) -> R<Image> {
        let (pixels, scatter) = self.read()?;
        // Declared before execution: f32 GPU vs f64 oracle; strong enough to detect an omitted
        // sample or optical-depth stage on the chosen rays, not exact across arbitrary hardware.
        let close = |p: f32, expected: f64| {
            p.is_finite() && (f64::from(p) - expected).abs() <= 0.0002 + 0.00015 * expected.abs()
        };
        for i in 0..PIXELS {
            let expected = oracle(rays[i], colors[i]).map_err(|e| format!("oracle: {e:?}"))?;
            for c in 0..3 {
                assert!(
                    close(pixels[i][c], expected.color[c]),
                    "pixel {i} rgb {c}, got {:?}, wanted {:?}",
                    pixels[i],
                    expected.color
                );
                assert!(
                    close(scatter[i][c], expected.scatter[c]),
                    "pixel {i} scatter {c}, got {:?}, wanted {:?}",
                    scatter[i],
                    expected.scatter
                );
            }
            assert_eq!(pixels[i][3].to_bits(), colors[i][3].to_bits());
            assert!((0.0..=1.0).contains(&scatter[i][3]));
            assert!(
                close(scatter[i][3], expected.transmittance),
                "pixel {i} T {:?}, expected {}",
                scatter[i],
                expected.transmittance
            );
            if expected.transmittance == 1. && expected.scatter == [0.; 3] {
                assert_eq!(pixels[i].map(f32::to_bits), colors[i].map(f32::to_bits));
                assert_eq!(scatter[i], [0., 0., 0., 1.]);
            }
        }
        Ok(scatter)
    }
}

fn chart() -> (Image, Vec<Ray>) {
    let mut rays = Vec::with_capacity(PIXELS);
    let mut colors = Vec::with_capacity(PIXELS);
    for i in 0..PIXELS {
        let direction = match i % 8 {
            1 => [0.2, 0., (1f32 - 0.04).sqrt()],
            2 => [-0.12, 0.06, (1f32 - 0.0144 - 0.0036).sqrt()],
            3 => [0., 0., -1.],
            4 => [1., 0., 0.],
            5 => [0., 0.5, (1f32 - 0.25).sqrt()],
            6 => UNIT_LENGTH_BOUNDARIES[0].0,
            7 => UNIT_LENGTH_BOUNDARIES[1].0,
            _ => ray().direction,
        };
        let distance = match i / 8 {
            0 => MAX_DISTANCE,
            1 => [0., 7.99, 8., 8.5, 9., 10., 15., 18.][i % 8],
            _ => 13. + (i % 8) as f32,
        };
        let mut background = SOURCE;
        background[0] += i as f32 * 0.125;
        background[3] = (i % 5) as f32 * 0.25;
        colors.push(background);
        rays.push(Ray {
            direction,
            opaque_distance: distance,
        });
    }
    (colors, rays)
}

#[test]
fn verified_original_cloud_volume_warp_and_strict_fxc() -> R<()> {
    let scratch = tempdir()?;
    let first = scratch.path().join("first");
    let second = scratch.path().join("second");
    let compiler = sdk_fxc();
    build(&compiler, &first, "build-cloud-reference");
    build(&compiler, &second, "build-cloud-reference");
    let manifest = fs::read(first.join("manifest.json"))?;
    assert_eq!(manifest, fs::read(second.join("manifest.json"))?);
    let blobs = checked_programs(&first, Layout::CloudReference)?;
    assert!(checked_programs(&first, Layout::CloudWeatherReference).is_err());
    assert_eq!(blobs, checked_programs(&second, Layout::CloudReference)?);
    // Fixed, canonical contract: altered manifest and bytecode are rejected, not reinterpreted.
    let mut altered = serde_json::from_slice::<serde_json::Value>(&manifest)?;
    altered["abi"] = "gge.d3d11.fake.v1".into();
    fs::write(second.join("manifest.json"), serde_json::to_vec(&altered)?)?;
    assert!(checked_programs(&second, Layout::CloudReference).is_err());
    fs::write(second.join("manifest.json"), &manifest)?;
    let mut corrupted = blobs[0].to_vec();
    corrupted[0] ^= 1;
    fs::write(second.join("cloud_volume_cs.dxbc"), corrupted)?;
    assert!(checked_programs(&second, Layout::CloudReference).is_err());

    let g = Gpu::new(D3D_DRIVER_TYPE_WARP)?;
    let (colors, rays) = chart();
    let mut lab = Lab::new(&g, &blobs[0], &colors, &rays)?;
    lab.sentinel();
    let original = lab.submit(
        false,
        Settings {
            steps: 0,
            ..settings()
        },
    )?;
    assert_eq!(original.as_raw(), lab.source.as_raw());
    assert_eq!(lab.dispatches, 0);
    assert_eq!(g.read(&original)?, bytes(colors.as_flattened()));
    let (out, diag) = lab.read()?;
    assert!(out.iter().all(|x| *x == [7., 8., 9., 0.5]));
    assert!(diag.iter().all(|x| *x == [11., 12., 13., 0.25]));
    assert!(
        lab.submit(
            true,
            Settings {
                steps: 0,
                ..settings()
            }
        )
        .is_err()
    );
    assert_eq!(lab.dispatches, 0);

    // Vary optical path length, ray angle, alpha, steps, and opaque-depth clipping.
    let homogeneous = lab.check(settings(), &colors, &rays)?;
    for i in [6, 7] {
        assert!(
            homogeneous[i][3] < 0.5,
            "admitted boundary ray {i} must attenuate through the box"
        );
    }
    lab.check(
        Settings {
            steps: 1,
            ..settings()
        },
        &colors,
        &rays,
    )?;
    lab.check(
        Settings {
            extinction_per_meter: 0.,
            ..settings()
        },
        &colors,
        &rays,
    )?;
    lab.check(
        Settings {
            anisotropy: 0.8,
            sun_direction: UNIT_LENGTH_BOUNDARIES[0].0,
            ..settings()
        },
        &colors,
        &rays,
    )?;
    let s = Settings {
        variation: 1.,
        extinction_per_meter: 0.4,
        ..settings()
    };
    let initial = lab.check(s, &colors, &rays)?;
    let moved = Settings {
        time_seconds: 8.,
        ..s
    };
    let moved_pixels = lab.check(moved, &colors, &rays)?;
    let moved_raw = lab.read()?;
    lab.check(moved, &colors, &rays)?;
    assert_eq!(
        lab.read()?,
        moved_raw,
        "same scripted time/seed/camera must replay exactly on this device"
    );
    assert!((moved_pixels[0][3] - initial[0][3]).abs() > 0.001);
    let shifted = Settings {
        origin: [-2., 5., -8.],
        ..s
    };
    let shifted_pixels = lab.check(shifted, &colors, &rays)?;
    assert!((shifted_pixels[0][3] - moved_pixels[0][3]).abs() < 0.0002);
    // Invalid GPU rays fail closed on their pixels even if a synthetic producer was wrong.
    let mut bad_rays = rays.clone();
    bad_rays[0].direction[0] = f32::NAN;
    // One-bit neighbours of the admitted rays above must leave both outputs unchanged
    // by the cloud effect, even though their geometric paths still cross the volume.
    bad_rays[6].direction = UNIT_LENGTH_BOUNDARIES[0].1;
    bad_rays[7].direction = UNIT_LENGTH_BOUNDARIES[1].1;
    let mut bad_colors = colors.clone();
    bad_colors[1][0] = f32::NAN;
    let mut malformed = Lab::new(&g, &blobs[0], &bad_colors, &bad_rays)?;
    malformed.submit(true, s)?;
    let (bad_out, bad_diag) = malformed.read()?;
    for i in [0, 6, 7] {
        assert_eq!(bad_out[i].map(f32::to_bits), colors[i].map(f32::to_bits));
        assert_eq!(bad_diag[i], [0., 0., 0., 1.]);
    }
    assert_eq!(bad_out[1], [0.; 4]);
    assert_eq!(bad_diag[1], [0., 0., 0., 1.]);

    println!(
        "cloud-volume laboratory WARP | adapter={} FL={:x} | {} full-pixel oracle dispatches of {} pixels, four invalid-input witnesses incl. two unit boundaries | no hardware/game timing",
        g.name, g.fl, lab.dispatches, PIXELS
    );
    Ok(())
}

fn weather_chart() -> (Image, Vec<Ray>) {
    let (colors, _) = chart();
    let xs = [-0.75f32, -0.55, -0.35, -0.12, 0.12, 0.35, 0.55, 0.75];
    let rays = (0..PIXELS)
        .map(|i| {
            let x = xs[i % 8];
            let y = if i / 8 == 2 { 0.1 } else { 0. };
            Ray {
                direction: [x, y, (1. - x * x - y * y).sqrt()],
                opaque_distance: if i / 8 == 1 {
                    [0., 4., 8., 9., 10., 12., 16., 18.][i % 8]
                } else {
                    MAX_DISTANCE
                },
            }
        })
        .collect();
    (colors, rays)
}

// Exact same original weather source/entry and SDK flags as the production
// bundle; only the explicitly test-only comparison definitions are enabled.
fn detail_fixture_shader(fxc: &Path, out: &Path, define: &str) -> R<Vec<u8>> {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/cloud/cloud_weather_cs.hlsl");
    let result = Command::new(fxc)
        .args([
            "/nologo",
            "/Ges",
            "/WX",
            "/O3",
            "/T",
            "cs_5_0",
            "/E",
            "CSCloudWeatherReference",
            "/D",
            define,
            "/Fo",
        ])
        .arg(out)
        .arg(source)
        .output()?;
    assert!(
        result.status.success(),
        "strict weather comparison FXC: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(fs::read(out)?)
}

fn assert_exact_detail_elision(
    lab: &mut Lab<'_>,
    compiler: &Path,
    scratch: &Path,
    colors: &[[f32; 4]],
    rays: &[Ray],
) -> R<()> {
    use weather_support::parameters;
    let reference = detail_fixture_shader(
        compiler,
        &scratch.join("detail-before.dxbc"),
        "GGE_CLOUD_UNCONDITIONAL_DETAIL=1",
    )?;
    let counted = detail_fixture_shader(
        compiler,
        &scratch.join("detail-counts.dxbc"),
        "GGE_CLOUD_DETAIL_COUNTS=1",
    )?;
    let mut before = Lab::new(lab.g, &reference, colors, rays)?;
    let mut diagnostic = Lab::new_inner(lab.g, &counted, colors, rays, true)?;
    let mixed = parameters(Profile::Cumulus);
    let mut windy = parameters(Profile::Storm);
    windy.cloud.time_seconds = 8.;
    let mut reversed = windy;
    reversed.cloud.wind[0] = -windy.cloud.wind[0];
    let mut unvaried = parameters(Profile::Storm);
    unvaried.cloud.variation = 0.;
    let mut receipts = [[0u32; 4]; 4];
    for (index, params) in [mixed, windy, reversed, unvaried].into_iter().enumerate() {
        // Original full-pixel independent f64 oracle remains required for
        // the actual pack program, not just comparison to another shader.
        lab.check_weather(params, colors, rays)?;
        before.submit_weather(true, params)?;
        diagnostic.submit_weather(true, params)?;
        let raw = [lab.g.read(&lab.output)?, lab.g.read(&lab.diagnostic)?];
        assert_eq!(
            raw,
            [lab.g.read(&before.output)?, lab.g.read(&before.diagnostic)?]
        );
        assert_eq!(
            raw,
            [
                lab.g.read(&diagnostic.output)?,
                lab.g.read(&diagnostic.diagnostic)?
            ]
        );
        let counts = lab
            .g
            .read(&diagnostic.detail_counts.as_ref().expect("diagnostic u2").0)?;
        assert_eq!(counts.len(), PIXELS * 16);
        for pixel in counts.as_chunks::<16>().0 {
            let v: [f32; 4] = std::array::from_fn(|i| {
                f32::from_le_bytes(pixel[i * 4..i * 4 + 4].try_into().unwrap())
            });
            assert!(v.iter().all(|n| n.is_finite()
                && *n >= 0.
                && *n <= params.cloud.steps as f32
                && n.fract() == 0.));
            assert_eq!(v[0], v[1] + v[2] + v[3]);
            assert!(v[0] == 0. || v[0] == params.cloud.steps as f32);
            for (total, count) in receipts[index].iter_mut().zip(v) {
                *total += count as u32;
            }
        }
        assert!(receipts[index][0] > 0);
        assert!(lab.read()?.1.iter().any(|pixel| pixel[3] < 0.9));
    }
    let [samples, evaluated, masked, unvaried] = receipts[0];
    assert!(samples > 0 && evaluated > 0 && masked > 0 && unvaried == 0);
    for [samples, evaluated, masked, unvaried] in receipts[1..3].iter().copied() {
        assert!(samples > 0 && evaluated > 0 && samples == evaluated + masked && unvaried == 0);
    }
    let [samples, evaluated, masked, unvaried] = receipts[3];
    assert!(samples > 0 && evaluated == 0 && unvaried > 0 && samples == masked + unvaried);
    println!(
        "OWNED_CLOUD_DETAIL_OK samples/detail/mask/variation={receipts:?} exact raw composite and scatter/T; logical detail field evaluations only, no physical timing"
    );
    Ok(())
}

#[test]
fn verified_weather_shaped_cloud_volume_warp_and_strict_fxc() -> R<()> {
    use weather_support::{parameters, precision_cutoffs, tiny_normal_blend};
    let scratch = tempdir()?;
    let first = scratch.path().join("weather-first");
    let second = scratch.path().join("weather-second");
    let compiler = sdk_fxc();
    build(&compiler, &first, "build-cloud-weather-reference");
    build(&compiler, &second, "build-cloud-weather-reference");
    let manifest = fs::read(first.join("manifest.json"))?;
    assert_eq!(manifest, fs::read(second.join("manifest.json"))?);
    let blobs = checked_programs(&first, Layout::CloudWeatherReference)?;
    assert_eq!(
        blobs,
        checked_programs(&second, Layout::CloudWeatherReference)?
    );
    assert!(checked_programs(&first, Layout::CloudReference).is_err());
    let mut record: serde_json::Value = serde_json::from_slice(&manifest)?;
    let fields = record["effect"]["inputs"].as_array().unwrap();
    let weather_row = fields
        .iter()
        .position(|field| field["name"] == "coverage_extinction_gain_feather_vertical_taper")
        .expect("weather b0 contract");
    assert_eq!(
        fields[weather_row]["binding"]["program"],
        "cloud_weather_cs"
    );
    assert_eq!(fields[weather_row]["binding"]["offset_bytes"], 128);
    record["effect"]["inputs"][weather_row]["binding"]["offset_bytes"] = 112.into();
    fs::write(second.join("manifest.json"), serde_json::to_vec(&record)?)?;
    assert!(checked_programs(&second, Layout::CloudWeatherReference).is_err());
    fs::write(second.join("manifest.json"), &manifest)?;
    let mut corrupted = blobs[0].to_vec();
    corrupted[0] ^= 1;
    fs::write(second.join("cloud_weather_cs.dxbc"), corrupted)?;
    assert!(checked_programs(&second, Layout::CloudWeatherReference).is_err());

    let g = Gpu::new(D3D_DRIVER_TYPE_WARP)?;
    let (colors, rays) = weather_chart();
    let mut lab = Lab::new(&g, &blobs[0], &colors, &rays)?;
    let clear = parameters(Profile::Clear);
    let storm_params = parameters(Profile::Storm);
    let mut invalid = storm_params;
    invalid.weather.fraction = f32::NAN;
    let [(tie, above), (subnormal_peak, normal_peak)] = precision_cutoffs();
    let precision_empty = [tie, subnormal_peak, tiny_normal_blend()];
    lab.sentinel();
    for (enabled, params) in [
        (true, clear),
        (
            true,
            weather::Parameters {
                weather: Blend {
                    from: Profile::Storm,
                    to: Profile::Clear,
                    fraction: 1.,
                },
                ..storm_params
            },
        ),
        (true, precision_empty[0]),
        (true, precision_empty[1]),
        (true, precision_empty[2]),
        (false, invalid),
    ] {
        let source = lab.submit_weather(enabled, params)?;
        assert_eq!(source.as_raw(), lab.source.as_raw());
        assert_eq!(g.read(&source)?, bytes(colors.as_flattened()));
    }
    assert!(lab.submit_weather(true, invalid).is_err());
    assert_eq!(lab.dispatches, 0);
    let (out, diag) = lab.read()?;
    assert!(out.iter().all(|v| *v == [7., 8., 9., 0.5]));
    assert!(diag.iter().all(|v| *v == [11., 12., 13., 0.25]));

    // Values on the admitted side must still schedule the original bounded pass.
    // Their optical effect can be below the pixel precision; this is an admission test.
    for p in [above, normal_peak] {
        let before = lab.dispatches;
        lab.check_weather(p, &colors, &rays)?;
        assert_eq!(lab.dispatches, before + 1);
    }
    let cumulus_params = parameters(Profile::Cumulus);
    let cumulus = lab.check_weather(cumulus_params, &colors, &rays)?;
    let overcast = lab.check_weather(parameters(Profile::Overcast), &colors, &rays)?;
    let storm = lab.check_weather(storm_params, &colors, &rays)?;
    // Fixed fan witnesses: broken coverage at cumulus, increasing actual spatial extinction
    // at overcast/storm; the no-cloud pixel is an exact bypass, not a dimmed background.
    assert_eq!(cumulus[0], [0., 0., 0., 1.]);
    assert!(cumulus[4][3] < 0.9);
    assert!(overcast[0][3] < 0.9);
    assert!(storm[0][3] < overcast[0][3] - 0.05);
    for value in &storm[8..11] {
        assert_eq!(*value, [0., 0., 0., 1.]);
    }

    let transition = |fraction| weather::Parameters {
        weather: Blend {
            from: Profile::Cumulus,
            to: Profile::Overcast,
            fraction,
        },
        ..cumulus_params
    };
    assert_eq!(lab.check_weather(transition(0.), &colors, &rays)?, cumulus);
    assert_eq!(lab.check_weather(transition(1.), &colors, &rays)?, overcast);
    let midpoint = lab.check_weather(transition(0.5), &colors, &rays)?;
    let replay = lab.read()?;
    lab.check_weather(transition(0.5), &colors, &rays)?;
    assert_eq!(lab.read()?, replay);
    assert!(cumulus[0][3] > midpoint[0][3] && midpoint[0][3] > overcast[0][3]);
    let near_a = lab.check_weather(transition(0.499), &colors, &rays)?;
    let near_b = lab.check_weather(transition(0.501), &colors, &rays)?;
    assert!((near_a[0][3] - near_b[0][3]).abs() < 0.01);
    let from_clear = weather::Parameters {
        weather: Blend {
            from: Profile::Clear,
            to: Profile::Storm,
            fraction: 0.5,
        },
        ..storm_params
    };
    assert!(lab.check_weather(from_clear, &colors, &rays)?[4][3] < 0.99);

    let mut moved = transition(0.5);
    moved.cloud.time_seconds = 8.;
    let with_wind = lab.check_weather(moved, &colors, &rays)?;
    assert!((with_wind[0][3] - midpoint[0][3]).abs() > 0.001);
    let moved_raw = lab.read()?;
    lab.check_weather(moved, &colors, &rays)?;
    assert_eq!(lab.read()?, moved_raw);
    let mut shifted = transition(0.5);
    shifted.cloud.origin[0] = -2.;
    let shifted_pixels = lab.check_weather(shifted, &colors, &rays)?;
    assert!((shifted_pixels[0][3] - with_wind[0][3]).abs() < 0.0002);
    assert_exact_detail_elision(&mut lab, &compiler, scratch.path(), &colors, &rays)?;
    let checked_dispatches = lab.dispatches;

    // In addition to host rejection, explicitly test native shader defence using malformed
    // weather-row witnesses with the already owned, matching-size fixture textures.
    for (field, invalid_value) in [(0, f32::NAN), (1, 1.1), (2, 0.), (3, 0.5)] {
        let mut wire = storm_params
            .constants([W, H])
            .map_err(|e| format!("weather b0: {e:?}"))?;
        let offset = 128 + field * 4;
        wire[offset..offset + 4].copy_from_slice(&invalid_value.to_le_bytes());
        lab.dispatch_wire([1, 1, 1], &wire)?;
        let (out, diagnostics) = lab.read()?;
        for (observed, expected) in out.iter().zip(&colors) {
            assert_eq!(observed.map(f32::to_bits), expected.map(f32::to_bits));
        }
        assert!(diagnostics.iter().all(|v| *v == [0., 0., 0., 1.]));
    }
    // Also submit valid-but-precision-empty rows directly. They must preserve
    // the source and diagnostic exactly even without the host's no-dispatch gate.
    for p in precision_empty {
        let wire = p
            .constants([W, H])
            .map_err(|e| format!("weather b0: {e:?}"))?;
        lab.dispatch_wire([1, 1, 1], &wire)?;
        let (out, diagnostics) = lab.read()?;
        for (observed, expected) in out.iter().zip(&colors) {
            assert_eq!(observed.map(f32::to_bits), expected.map(f32::to_bits));
        }
        assert!(diagnostics.iter().all(|v| *v == [0., 0., 0., 1.]));
    }
    println!(
        "weather cloud lab WARP | adapter={} FL={:x} | {} full-pixel oracle dispatches of {} pixels, two-sided profile blends, zero/off no dispatch, three precision-empty no-dispatch/direct-b0 and two admitted witnesses, four invalid b0 witnesses | no hardware/game timing",
        g.name, g.fl, checked_dispatches, PIXELS
    );
    Ok(())
}
