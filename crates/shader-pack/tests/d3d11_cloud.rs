//! Development-only Microsoft FXC and actual owned D3D11 WARP readback, not a game path.
#![cfg(all(windows, target_arch = "x86_64"))]
mod cloud_support;
// Other pass helpers in this shared module belong to the existing SDR/WARP fixtures.
#[allow(dead_code)]
mod sdr_support;
use cloud_support::*;
use gge_shader_pack::{
    Layout, checked_programs,
    cloud::{self, Action, MAX_DISTANCE, Ray, Settings},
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
fn build(fxc: &Path, out: &Path) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/cloud");
    let output = Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
        .arg("build-cloud-reference")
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
    dispatches: u32,
}

impl<'a> Lab<'a> {
    fn new(g: &'a Gpu, shader: &[u8], colors: &[[f32; 4]], rays: &[Ray]) -> R<Self> {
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
        Ok(Self {
            g,
            shader: take(cs, "cloud CS")?,
            source,
            ray_tex,
            output,
            diagnostic,
            srv,
            uav,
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
        let Action::Dispatch { groups } = action else {
            return Ok(self.source.clone());
        };
        let constants = params
            .constants([W, H])
            .map_err(|e| format!("cloud b0: {e:?}"))?;
        let cb = self.g.buf(D3D11_BIND_CONSTANT_BUFFER, &constants)?;
        let srvs = [Some(self.srv[0].clone()), Some(self.srv[1].clone())];
        let uavs = [Some(self.uav[0].clone()), Some(self.uav[1].clone())];
        // SAFETY: the dedicated context and four immutable identities are owned by this lab.
        // Slots and dimensions agree with verified ABI; unbind all used slots before readback.
        unsafe {
            self.g.ctx.CSSetShader(&self.shader, None);
            self.g.ctx.CSSetConstantBuffers(0, Some(&[Some(cb)]));
            self.g.ctx.CSSetShaderResources(0, Some(&srvs));
            self.g
                .ctx
                .CSSetUnorderedAccessViews(0, 2, Some(uavs.as_ptr()), None);
            self.g.ctx.Dispatch(groups[0], groups[1], groups[2]);
            self.g
                .ctx
                .CSSetUnorderedAccessViews(0, 2, Some([None, None].as_ptr()), None);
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
        let (pixels, scatter) = self.read()?;
        // Declared before execution: f32 GPU vs f64 oracle; strong enough to detect an omitted
        // sample or optical-depth stage on the chosen rays, not exact across arbitrary hardware.
        let close = |p: f32, expected: f64| {
            p.is_finite() && (f64::from(p) - expected).abs() <= 0.0002 + 0.00015 * expected.abs()
        };
        for i in 0..PIXELS {
            let expected = cloud::reference(params, rays[i], colors[i])
                .map_err(|e| format!("oracle: {e:?}"))?;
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
    build(&compiler, &first);
    build(&compiler, &second);
    let manifest = fs::read(first.join("manifest.json"))?;
    assert_eq!(manifest, fs::read(second.join("manifest.json"))?);
    let blobs = checked_programs(&first, Layout::CloudReference)?;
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
