//! Developer-only offline compiler entry point; verify never invokes a process.
#![forbid(unsafe_code)]
use gge_shader_pack::{Layout, checked_programs, offline_manifest};
use std::error::Error;
use std::ffi::OsString;
use std::fs::{File, create_dir};
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode};
use tempfile::Builder;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "usage: gge-shader-pack <build|build-scene-depth|build-surface-motion|build-lit-water|build-preview-sdr|build-exposure|build-cloud-reference|build-cloud-weather-reference|build-cloud-temporal-lab|build-cloud-reduced-owned-lab|build-ao-owned-lab|build-ao-spatial-owned-lab|build-ao-runtime-lab|build-depth-hierarchy-owned-lab|build-ao-reduced-owned-lab|build-ssr-owned-lab|build-ssr-spatial-owned-lab|build-ssr-fresnel-owned-lab|build-ssr-environment-owned-lab|build-ssr-hierarchy-owned-lab|build-diffuse-owned-lab|build-diffuse-hierarchy-owned-lab|build-diffuse-spatial-owned-lab|build-hemisphere-ambient-owned-lab|build-horizon-ao-owned-lab|build-contact-owned-lab|build-contact-disk-owned-lab|build-contact-relief-owned-lab|build-weather-light-lab|build-weather-atmosphere-owned-lab|build-weather-solar-disk-owned-lab|build-fog-owned-lab|build-fog-reduced-owned-lab|build-fog-local-owned-lab|build-fog-density-owned-lab|build-water-owned-lab|build-water-detail-foam-owned-lab|build-water-medium-owned-lab|build-material-owned-lab|build-material-clear-coat-owned-lab|build-skin-diffusion-owned-lab|build-material-spotlight-owned-lab|build-cloud-shadow-lab|build-cloud-self-shadow-owned-lab|build-cloud-multiple-scatter-owned-lab|build-color-grade-owned-lab|build-color-lut-owned-lab|build-spatial-aa-owned-lab|build-sharpen-owned-lab|build-dof-owned-lab|build-lens-optics-owned-lab|build-bloom-owned-lab|build-linear-g01-owned-lab|build-ldr-gain-owned-lab> --fxc <absolute SDK fxc.exe> --shaders <source dir> --out <NEW directory> | <verify|verify-scene-depth|verify-surface-motion|verify-lit-water|verify-preview-sdr|verify-exposure|verify-cloud-reference|verify-cloud-weather-reference|verify-cloud-temporal-lab|verify-cloud-reduced-owned-lab|verify-ao-owned-lab|verify-ao-spatial-owned-lab|verify-ao-runtime-lab|verify-depth-hierarchy-owned-lab|verify-ao-reduced-owned-lab|verify-ssr-owned-lab|verify-ssr-spatial-owned-lab|verify-ssr-fresnel-owned-lab|verify-ssr-environment-owned-lab|verify-ssr-hierarchy-owned-lab|verify-diffuse-owned-lab|verify-diffuse-hierarchy-owned-lab|verify-diffuse-spatial-owned-lab|verify-hemisphere-ambient-owned-lab|verify-horizon-ao-owned-lab|verify-contact-owned-lab|verify-contact-disk-owned-lab|verify-contact-relief-owned-lab|verify-weather-light-lab|verify-weather-atmosphere-owned-lab|verify-weather-solar-disk-owned-lab|verify-fog-owned-lab|verify-fog-reduced-owned-lab|verify-fog-local-owned-lab|verify-fog-density-owned-lab|verify-water-owned-lab|verify-water-detail-foam-owned-lab|verify-water-medium-owned-lab|verify-material-owned-lab|verify-material-clear-coat-owned-lab|verify-skin-diffusion-owned-lab|verify-material-spotlight-owned-lab|verify-cloud-shadow-lab|verify-cloud-self-shadow-owned-lab|verify-cloud-multiple-scatter-owned-lab|verify-color-grade-owned-lab|verify-color-lut-owned-lab|verify-spatial-aa-owned-lab|verify-sharpen-owned-lab|verify-dof-owned-lab|verify-lens-optics-owned-lab|verify-bloom-owned-lab|verify-linear-g01-owned-lab|verify-ldr-gain-owned-lab> --bundle <directory>";

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    File::create_new(path)?.write_all(bytes)?;
    Ok(())
}

fn build(fxc: &Path, shaders: &Path, out: &Path, layout: Layout) -> Result<()> {
    if !cfg!(windows) {
        return Err("the offline FXC build requires Windows; use verify on other platforms".into());
    }
    if !fxc.is_absolute() || !fxc.is_file() {
        return Err("pass the absolute path to the trusted Windows SDK x64 fxc.exe".into());
    }
    if out.try_exists()? {
        return Err("output already exists; choose a NEW directory".into());
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stage = Builder::new().prefix("gge-shaders-").tempdir_in(parent)?;
    let specs = layout.specs();
    for s in specs {
        let result = Command::new(fxc)
            .args([
                "/nologo", "/Ges", "/WX", "/O3", "/T", s.profile, "/E", s.entry, "/Fo",
            ])
            .arg(stage.path().join(s.file))
            .arg(shaders.join(s.source))
            .output()?;
        if !result.status.success() {
            return Err(format!(
                "FXC failed for {} ({}): {}{}",
                s.id,
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            )
            .into());
        }
    }
    let manifest = offline_manifest(stage.path(), layout)?;
    write_new(&stage.path().join("manifest.json"), &manifest)?;
    let blobs = checked_programs(stage.path(), layout)?;
    // Only claim a fresh path after all compiler runs and verification. Never overwrite a release.
    // A publish I/O failure may leave an incomplete directory. The manifest is always written last.
    create_dir(out)?;
    for (spec, blob) in specs.iter().zip(blobs) {
        write_new(&out.join(spec.file), &blob)?;
    }
    write_new(&out.join("manifest.json"), &manifest)?;
    println!(
        "Built {} verified shaders in {}",
        specs.len(),
        out.display()
    );
    Ok(())
}

fn command(name: &OsString) -> Option<(bool, Layout)> {
    match name.to_str()? {
        "build" => Some((true, Layout::Copy)),
        "verify" => Some((false, Layout::Copy)),
        "build-scene-depth" => Some((true, Layout::SceneDepth)),
        "verify-scene-depth" => Some((false, Layout::SceneDepth)),
        "build-cloud-reference" => Some((true, Layout::CloudReference)),
        "verify-cloud-reference" => Some((false, Layout::CloudReference)),
        "build-cloud-weather-reference" => Some((true, Layout::CloudWeatherReference)),
        "verify-cloud-weather-reference" => Some((false, Layout::CloudWeatherReference)),
        "build-cloud-shadow-lab" => Some((true, Layout::CloudShadowLab)),
        "verify-cloud-shadow-lab" => Some((false, Layout::CloudShadowLab)),
        "build-cloud-multiple-scatter-owned-lab" => {
            Some((true, Layout::CloudMultipleScatterOwnedLab))
        }
        "verify-cloud-multiple-scatter-owned-lab" => {
            Some((false, Layout::CloudMultipleScatterOwnedLab))
        }
        "build-cloud-self-shadow-owned-lab" => Some((true, Layout::CloudSelfShadowOwnedLab)),
        "verify-cloud-self-shadow-owned-lab" => Some((false, Layout::CloudSelfShadowOwnedLab)),
        "build-color-lut-owned-lab" => Some((true, Layout::ColorLutOwnedLab)),
        "verify-color-lut-owned-lab" => Some((false, Layout::ColorLutOwnedLab)),
        "build-spatial-aa-owned-lab" => Some((true, Layout::SpatialAaOwnedLab)),
        "verify-spatial-aa-owned-lab" => Some((false, Layout::SpatialAaOwnedLab)),
        "build-sharpen-owned-lab" => Some((true, Layout::SharpenOwnedLab)),
        "verify-sharpen-owned-lab" => Some((false, Layout::SharpenOwnedLab)),
        "build-dof-owned-lab" => Some((true, Layout::DofOwnedLab)),
        "verify-dof-owned-lab" => Some((false, Layout::DofOwnedLab)),
        "build-lens-optics-owned-lab" => Some((true, Layout::LensOpticsOwnedLab)),
        "verify-lens-optics-owned-lab" => Some((false, Layout::LensOpticsOwnedLab)),
        "build-linear-g01-owned-lab" => Some((true, Layout::LinearG01OwnedLab)),
        "verify-linear-g01-owned-lab" => Some((false, Layout::LinearG01OwnedLab)),
        "build-ldr-gain-owned-lab" => Some((true, Layout::LdrGainOwnedLab)),
        "verify-ldr-gain-owned-lab" => Some((false, Layout::LdrGainOwnedLab)),
        "build-color-grade-owned-lab" => Some((true, Layout::ColorGradeOwnedLab)),
        "verify-color-grade-owned-lab" => Some((false, Layout::ColorGradeOwnedLab)),
        "build-bloom-owned-lab" => Some((true, Layout::BloomOwnedLab)),
        "verify-bloom-owned-lab" => Some((false, Layout::BloomOwnedLab)),
        "build-material-owned-lab" => Some((true, Layout::MaterialOwnedLab)),
        "verify-material-owned-lab" => Some((false, Layout::MaterialOwnedLab)),
        "build-material-clear-coat-owned-lab" => Some((true, Layout::MaterialClearCoatOwnedLab)),
        "verify-material-clear-coat-owned-lab" => Some((false, Layout::MaterialClearCoatOwnedLab)),
        "build-material-spotlight-owned-lab" => Some((true, Layout::MaterialSpotlightOwnedLab)),
        "verify-material-spotlight-owned-lab" => Some((false, Layout::MaterialSpotlightOwnedLab)),
        "build-skin-diffusion-owned-lab" => Some((true, Layout::SkinDiffusionOwnedLab)),
        "verify-skin-diffusion-owned-lab" => Some((false, Layout::SkinDiffusionOwnedLab)),
        "build-water-owned-lab" => Some((true, Layout::WaterOwnedLab)),
        "verify-water-owned-lab" => Some((false, Layout::WaterOwnedLab)),
        "build-water-detail-foam-owned-lab" => Some((true, Layout::WaterDetailFoamOwnedLab)),
        "verify-water-detail-foam-owned-lab" => Some((false, Layout::WaterDetailFoamOwnedLab)),
        "build-water-medium-owned-lab" => Some((true, Layout::WaterMediumOwnedLab)),
        "verify-water-medium-owned-lab" => Some((false, Layout::WaterMediumOwnedLab)),
        "build-fog-owned-lab" => Some((true, Layout::FogOwnedLab)),
        "verify-fog-owned-lab" => Some((false, Layout::FogOwnedLab)),
        "build-fog-reduced-owned-lab" => Some((true, Layout::FogReducedOwnedLab)),
        "verify-fog-reduced-owned-lab" => Some((false, Layout::FogReducedOwnedLab)),
        "build-fog-local-owned-lab" => Some((true, Layout::FogLocalOwnedLab)),
        "verify-fog-local-owned-lab" => Some((false, Layout::FogLocalOwnedLab)),
        "build-fog-density-owned-lab" => Some((true, Layout::FogDensityOwnedLab)),
        "verify-fog-density-owned-lab" => Some((false, Layout::FogDensityOwnedLab)),
        "build-weather-light-lab" => Some((true, Layout::WeatherLightLab)),
        "verify-weather-light-lab" => Some((false, Layout::WeatherLightLab)),
        "build-contact-relief-owned-lab" => Some((true, Layout::ContactReliefOwnedLab)),
        "verify-contact-relief-owned-lab" => Some((false, Layout::ContactReliefOwnedLab)),
        "build-contact-disk-owned-lab" => Some((true, Layout::ContactDiskOwnedLab)),
        "verify-contact-disk-owned-lab" => Some((false, Layout::ContactDiskOwnedLab)),
        "build-weather-solar-disk-owned-lab" => Some((true, Layout::WeatherSolarDiskOwnedLab)),
        "verify-weather-solar-disk-owned-lab" => Some((false, Layout::WeatherSolarDiskOwnedLab)),
        "build-weather-atmosphere-owned-lab" => Some((true, Layout::WeatherAtmosphereOwnedLab)),
        "verify-weather-atmosphere-owned-lab" => Some((false, Layout::WeatherAtmosphereOwnedLab)),
        "build-contact-owned-lab" => Some((true, Layout::ContactOwnedLab)),
        "verify-contact-owned-lab" => Some((false, Layout::ContactOwnedLab)),
        "build-diffuse-hierarchy-owned-lab" => Some((true, Layout::DiffuseHierarchyOwnedLab)),
        "verify-diffuse-hierarchy-owned-lab" => Some((false, Layout::DiffuseHierarchyOwnedLab)),
        "build-diffuse-spatial-owned-lab" => Some((true, Layout::DiffuseSpatialOwnedLab)),
        "verify-diffuse-spatial-owned-lab" => Some((false, Layout::DiffuseSpatialOwnedLab)),
        "build-hemisphere-ambient-owned-lab" => Some((true, Layout::HemisphereAmbientOwnedLab)),
        "verify-hemisphere-ambient-owned-lab" => Some((false, Layout::HemisphereAmbientOwnedLab)),
        "build-horizon-ao-owned-lab" => Some((true, Layout::HorizonAoOwnedLab)),
        "verify-horizon-ao-owned-lab" => Some((false, Layout::HorizonAoOwnedLab)),
        "build-diffuse-owned-lab" => Some((true, Layout::DiffuseOwnedLab)),
        "verify-diffuse-owned-lab" => Some((false, Layout::DiffuseOwnedLab)),
        "build-ssr-hierarchy-owned-lab" => Some((true, Layout::SsrHierarchyOwnedLab)),
        "verify-ssr-hierarchy-owned-lab" => Some((false, Layout::SsrHierarchyOwnedLab)),
        "build-ssr-spatial-owned-lab" => Some((true, Layout::SsrSpatialOwnedLab)),
        "verify-ssr-spatial-owned-lab" => Some((false, Layout::SsrSpatialOwnedLab)),
        "build-ssr-environment-owned-lab" => Some((true, Layout::SsrEnvironmentOwnedLab)),
        "verify-ssr-environment-owned-lab" => Some((false, Layout::SsrEnvironmentOwnedLab)),
        "build-ssr-fresnel-owned-lab" => Some((true, Layout::SsrFresnelOwnedLab)),
        "verify-ssr-fresnel-owned-lab" => Some((false, Layout::SsrFresnelOwnedLab)),
        "build-ssr-owned-lab" => Some((true, Layout::SsrOwnedLab)),
        "verify-ssr-owned-lab" => Some((false, Layout::SsrOwnedLab)),
        "build-ao-spatial-owned-lab" => Some((true, Layout::AoSpatialOwnedLab)),
        "verify-ao-spatial-owned-lab" => Some((false, Layout::AoSpatialOwnedLab)),
        "build-ao-owned-lab" => Some((true, Layout::AoOwnedLab)),
        "verify-ao-owned-lab" => Some((false, Layout::AoOwnedLab)),
        "build-ao-runtime-lab" => Some((true, Layout::AoRuntimeLab)),
        "verify-ao-runtime-lab" => Some((false, Layout::AoRuntimeLab)),
        "build-depth-hierarchy-owned-lab" => Some((true, Layout::DepthHierarchyOwnedLab)),
        "verify-depth-hierarchy-owned-lab" => Some((false, Layout::DepthHierarchyOwnedLab)),
        "build-ao-reduced-owned-lab" => Some((true, Layout::AoReducedOwnedLab)),
        "verify-ao-reduced-owned-lab" => Some((false, Layout::AoReducedOwnedLab)),
        "build-cloud-temporal-lab" => Some((true, Layout::CloudTemporalLab)),
        "verify-cloud-temporal-lab" => Some((false, Layout::CloudTemporalLab)),
        "build-cloud-reduced-owned-lab" => Some((true, Layout::CloudReducedOwnedLab)),
        "verify-cloud-reduced-owned-lab" => Some((false, Layout::CloudReducedOwnedLab)),
        "build-exposure" => Some((true, Layout::AutoExposure)),
        "verify-exposure" => Some((false, Layout::AutoExposure)),
        "build-preview-sdr" => Some((true, Layout::PreviewSdr)),
        "verify-preview-sdr" => Some((false, Layout::PreviewSdr)),
        "build-lit-water" => Some((true, Layout::LitWater)),
        "verify-lit-water" => Some((false, Layout::LitWater)),
        "build-surface-motion" => Some((true, Layout::SurfaceMotion)),
        "verify-surface-motion" => Some((false, Layout::SurfaceMotion)),
        _ => None,
    }
}

fn run(args: &[OsString]) -> Result<()> {
    let (build_mode, layout) = args.first().and_then(command).ok_or(USAGE)?;
    match args {
        [_, flag, dir] if !build_mode && flag == "--bundle" => {
            let blobs = checked_programs(Path::new(dir), layout)?;
            if let (Layout::Copy | Layout::SceneDepth, [vs, ps]) = (layout, blobs.as_slice()) {
                println!(
                    "Verified {}: VS {} bytes; PS {} bytes",
                    layout.abi(),
                    vs.len(),
                    ps.len()
                );
            } else {
                println!("Verified {}: {} fixed programs", layout.abi(), blobs.len());
            }
            Ok(())
        }
        [_, a, compiler, b, src, c, out]
            if build_mode && a == "--fxc" && b == "--shaders" && c == "--out" =>
        {
            build(Path::new(compiler), Path::new(src), Path::new(out), layout)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
