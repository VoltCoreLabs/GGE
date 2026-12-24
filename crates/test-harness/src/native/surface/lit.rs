//! One original wet scene, one pose/depth test, four simultaneous MRTs. No foreign device or game.
pub(in crate::native) mod inputs;
use super::{DepthSlot, Gpu, Stamp, Target, texel, validate};
use crate::{
    lit_model::{CLEAR_SKY, Light},
    native::{
        ReadMap, descriptor,
        scene::{Reset, buffer},
        texture,
    },
    scene_model::SIZE,
    surface_model::{POSES, Pose, SceneSet, Surface, expected_for},
};
use std::{
    cell::{Cell, RefCell},
    num::NonZeroU64,
};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

const MANIFEST: &[u8] = include_bytes!("../../../../../shaders/scene/lit-water-sm5/manifest.json");
const NO_HISTORY: &[u8] =
    include_bytes!("../../../../../shaders/scene/lit-water-sm5/lit_no_history_ps.dxbc");
const HISTORY: &[u8] =
    include_bytes!("../../../../../shaders/scene/lit-water-sm5/lit_history_ps.dxbc");
pub(super) fn programs() -> Result<(&'static [u8], &'static [u8]), String> {
    let p = gge_shader_pack::verify_lit_water_slices(MANIFEST, NO_HISTORY, HISTORY)
        .map_err(|e| format!("embedded lit-water bundle: {e}"))?;
    Ok((p.lit_no_history_ps, p.lit_history_ps))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Case {
    Key,
    Raking,
}
impl Case {
    fn index(self) -> usize {
        match self {
            Self::Key => 0,
            Self::Raking => 1,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Raking => "raking",
        }
    }
    fn light(self) -> Light {
        match self {
            Self::Key => Light::KEY,
            Self::Raking => Light::RAKING,
        }
    }
}
struct Submitted {
    serial: NonZeroU64,
    stamp: Stamp,
    light: Case,
    depth: ID3D11Texture2D,
}
pub(super) struct Outputs {
    pub(super) hdr: Target,
    pub(super) mask: Target,
    depth_read: ID3D11Texture2D,
    uniforms: [[ID3D11Buffer; 3]; 2],
    last: RefCell<Option<Submitted>>,
    sequence: Cell<u64>,
}
impl Outputs {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self, String> {
        let row = |light: Light| {
            let b = |kind| buffer(device, D3D11_BIND_CONSTANT_BUFFER, &light.constants(kind)?);
            Ok::<_, String>([b(Surface::Facet)?, b(Surface::Water)?, b(Surface::Panel)?])
        };
        let depth_read = texture(
            device,
            &D3D11_TEXTURE2D_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..descriptor(SIZE.0, SIZE.1)
            },
        )?;
        Ok(Self {
            hdr: Target::new(device)?,
            mask: Target::with_format(device, DXGI_FORMAT_R32_UINT)?,
            depth_read,
            uniforms: [row(Light::KEY)?, row(Light::RAKING)?],
            last: RefCell::new(None),
            sequence: Cell::new(0),
        })
    }
    pub(super) fn invalidate(&self) -> Result<(), String> {
        self.last
            .try_borrow_mut()
            .map_err(|_| "frame consumer is using these resources")?
            .take();
        Ok(())
    }
    pub(super) fn clear_and_draw(&self, ctx: &ID3D11DeviceContext, case: Case) {
        // SAFETY: this method is called only with this fixture's four MRTs and matching D32
        // bound. VB has 15 initialized vertices; each range refers to its own geometry/material.
        unsafe {
            ctx.ClearRenderTargetView(&self.hdr.view, &CLEAR_SKY);
            ctx.ClearRenderTargetView(&self.mask.view, &[0.; 4]);
            for ((count, start), cb) in [(3, 0), (6, 9), (6, 3)]
                .into_iter()
                .zip(&self.uniforms[case.index()])
            {
                ctx.PSSetConstantBuffers(1, Some(&[Some(cb.clone())]));
                ctx.Draw(count, start);
            }
        }
    }
    pub(super) fn record(&self, slot: &DepthSlot, stamp: Stamp, case: Case) -> Result<(), String> {
        // Even rendering the same logical frame under A→B→A lighting is a new submission.
        let seq = self
            .sequence
            .get()
            .checked_add(1)
            .and_then(NonZeroU64::new)
            .ok_or("wet submission counter exhausted")?;
        self.sequence.set(seq.get());
        self.last.replace(Some(Submitted {
            serial: seq,
            stamp,
            light: case,
            depth: slot.resource.clone(),
        }));
        Ok(())
    }
}

pub(super) fn stage_inputs(
    ctx: &ID3D11DeviceContext,
    gpu: &Gpu,
    slot: &DepthSlot,
    pose: Pose,
    case: Case,
) -> Result<(), String> {
    let req = inputs::request(gpu, pose);
    inputs::FrameInputs::acquire(gpu, slot, pose, case, req)?.stage(ctx, req)
}

pub(in crate::native) struct Receipt {
    inputs: inputs::Report,
    stamp: Stamp,
    case: Case,
    counts: [u32; 4],
    peak: f32,
    water_xy: (u32, u32),
    water_rgb: [f32; 3],
    marker: [u32; 2],
    unchanged: Option<usize>,
}
impl Receipt {
    pub(in crate::native) fn print(&self, driver: &str) {
        self.inputs.print(driver);
        println!(
            "PASS lit-water driver={driver} frame={} light={} generation={} size=64x64 same_frame_five_target_pixels={} sky={} facet={} panel={} water={} peak_linear_rgb={:.6} water_probe=({},{}) water_rgb=[{:.6},{:.6},{:.6}] mask_32_42={} mask_32_37={} fixed_camera_nonlight_bytes_equal={}",
            self.stamp.frame,
            self.case.name(),
            self.stamp.generation,
            self.counts.iter().sum::<u32>(),
            self.counts[0],
            self.counts[1],
            self.counts[2],
            self.counts[3],
            self.peak,
            self.water_xy.0,
            self.water_xy.1,
            self.water_rgb[0],
            self.water_rgb[1],
            self.water_rgb[2],
            self.marker[0],
            self.marker[1],
            self.unchanged
                .map_or_else(|| "not_compared".to_owned(), |v| v.to_string())
        );
    }
}

/// All five resources come from the same immutable draw stamp and camera. Within the
/// accepted pixel mask the references are world-space intersections, not one MRT used to
/// "verify" another. Mixed render/light receipts are rejected before even mapping anything.
fn qualify(
    ctx: &ID3D11DeviceContext,
    gpu: &Gpu,
    slot: &DepthSlot,
    pose: Pose,
    case: Case,
) -> Result<Receipt, String> {
    let o = gpu.lit.as_ref().ok_or("wet resources unavailable")?;
    let stamp = Stamp {
        generation: gpu.generation,
        frame: pose.id,
    };
    let matching = o
        .last
        .borrow()
        .as_ref()
        .is_some_and(|v| v.stamp == stamp && v.light == case && v.depth == slot.resource);
    if slot.submitted.get() != Some(stamp) || !matching {
        return Err("mixed wet frame, generation or lamp receipt".into());
    }
    let temporal = validate(ctx, gpu, pose)?;
    let mut counts = [0u32; 4];
    let mut marker = [None; 2];
    ReadMap::new(ctx, &o.mask.read)?.rows_for_format(SIZE, DXGI_FORMAT_R32_UINT, |y, row| {
        for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
            let Some(s) = expected_for(SceneSet::WithWater, pose, x as u32, y) else {
                continue;
            };
            let idx = match s.surface {
                Surface::Sky => 0,
                Surface::Facet => 1,
                Surface::Panel => 2,
                Surface::Water => 3,
            };
            let got = u32::from_le_bytes(*p);
            if got != u32::from(s.surface == Surface::Water) {
                return Err(format!(
                    "wet frame {} water mask ({x},{y})={got}, expected {:?}",
                    pose.id, s.surface
                ));
            }
            counts[idx] += 1;
            if (x, y) == (32, 42) {
                marker[0] = Some(got)
            }
            if (x, y) == (32, 37) {
                marker[1] = Some(got)
            }
        }
        Ok(())
    })?;
    if counts.iter().sum::<u32>() != temporal.histogram.iter().sum::<u32>()
        || counts.iter().sum::<u32>() < 2500
        || counts.iter().any(|n| *n < 100)
    {
        return Err("insufficient coherent wet coverage on this camera pose".into());
    }
    // The chosen reference and translated poses keep both preselected probes inside the
    // accepted domain. Other cameras would need new probes, not a guessed mask value.
    let marker = match (marker[0], marker[1]) {
        (Some(a), Some(b)) => [a, b],
        _ => return Err("wet material probe lies outside the accepted interior".into()),
    };
    ReadMap::new(ctx, &o.depth_read)?.rows_for_format(
        SIZE,
        DXGI_FORMAT_R32_TYPELESS,
        |y, row| {
            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                let Some(s) = expected_for(SceneSet::WithWater, pose, x as u32, y) else {
                    continue;
                };
                let got = f32::from_le_bytes(*p);
                if !got.is_finite() || (got - s.d32()).abs() > 2e-5 {
                    return Err(format!(
                        "wet frame {} D32 ({x},{y})={got}, expected {}",
                        pose.id,
                        s.d32()
                    ));
                }
            }
            Ok(())
        },
    )?;
    let mut water = None;
    let mut peak = 0f32;
    ReadMap::new(ctx, &o.hdr.read)?.rows_for_format(
        SIZE,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        |y, row| {
            for (x, p) in row.as_chunks::<16>().0.iter().enumerate() {
                let Some(s) = expected_for(SceneSet::WithWater, pose, x as u32, y) else {
                    continue;
                };
                let got = texel(p);
                let expected = case.light().hdr(s);
                for (i, (a, b)) in got.iter().zip(expected).enumerate() {
                    let tol = if i < 3 && s.surface != Surface::Sky {
                        4e-5
                    } else {
                        0.
                    };
                    if !a.is_finite() || (a - b).abs() > tol {
                        return Err(format!(
                            "wet frame {} HDR ({x},{y})={got:?}, expected {expected:?}",
                            pose.id
                        ));
                    }
                    if i < 3 {
                        peak = peak.max(*a);
                    }
                }
                if s.surface == Surface::Water && water.is_none() {
                    water = Some(((x as u32, y), [got[0], got[1], got[2]]));
                }
            }
            Ok(())
        },
    )?;
    if case == Case::Key && peak <= 1. {
        return Err("key light did not preserve linear HDR headroom".into());
    }
    let (water_xy, water_rgb) = water.ok_or("no visible water reference")?;
    let req = inputs::request(gpu, pose);
    let inputs = inputs::FrameInputs::acquire(gpu, slot, pose, case, req)?.probe(ctx, req)?;
    Ok(Receipt {
        inputs,
        stamp,
        case,
        counts,
        peak,
        water_xy,
        water_rgb,
        marker,
        unchanged: None,
    })
}

fn nonlight_bytes(ctx: &ID3D11DeviceContext, gpu: &Gpu) -> Result<Vec<u8>, String> {
    let o = gpu.lit.as_ref().ok_or("wet readbacks unavailable")?;
    let mut bytes = Vec::with_capacity(SIZE.0 as usize * SIZE.1 as usize * (16 + 16 + 4 + 4));
    for (tex, fmt) in [
        (&gpu.normal.read, DXGI_FORMAT_R32G32B32A32_FLOAT),
        (&gpu.motion.read, DXGI_FORMAT_R32G32B32A32_FLOAT),
        (&o.mask.read, DXGI_FORMAT_R32_UINT),
        (&o.depth_read, DXGI_FORMAT_R32_TYPELESS),
    ] {
        ReadMap::new(ctx, tex)?.rows_for_format(SIZE, fmt, |_, row| {
            bytes.extend_from_slice(row);
            Ok(())
        })?;
    }
    Ok(bytes)
}
pub(in crate::native) fn exercise(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    export: bool,
) -> Result<([Receipt; 3], Vec<crate::export_scene::Captured>), String> {
    // A separate generation is important: dry-scene history isn't this wet scene's history.
    let gpu = Gpu::for_scene(device, NonZeroU64::new(2).unwrap(), SceneSet::WithWater)?;
    let (first, next) = (DepthSlot::new(device)?, DepthSlot::new(device)?);
    let _reset = Reset(ctx);
    let source = &gpu.lit.as_ref().ok_or("wet HDR unavailable")?.hdr;
    let mut pass =
        crate::native::preview::Pass::new(device, ctx, gpu.generation, &source.gpu, export)?;
    let mut captures = Vec::new();
    let mut capture = |pose, slot: &DepthSlot, case: Case| -> Result<(), String> {
        use crate::native::preview::Export;
        let req = inputs::request(&gpu, pose);
        let packet = inputs::FrameInputs::acquire(&gpu, slot, pose, case, req)?;
        pass.with_export(ctx, &packet, req, export, |result| match result {
            Export::Display(pixels) if export => {
                captures.push(pixels);
                Ok(())
            }
            Export::Original(srv) if !export && srv == &source.sample => Ok(()),
            _ => Err("owned graph returned the wrong export".into()),
        })
    };
    gpu.draw_inner(ctx, 0, &first, None, Some(Case::Key))?;
    let a = qualify(ctx, &gpu, &first, POSES[0], Case::Key)?;
    capture(POSES[0], &first, Case::Key)?;
    if a.marker != [1, 0] {
        return Err("reference camera lost independent water occlusion probes".into());
    }
    gpu.draw_inner(ctx, 1, &next, Some(&first), Some(Case::Key))?;
    let b = qualify(ctx, &gpu, &next, POSES[1], Case::Key)?;
    capture(POSES[1], &next, Case::Key)?;
    let prior = nonlight_bytes(ctx, &gpu)?;
    gpu.draw_inner(ctx, 1, &next, Some(&first), Some(Case::Raking))?;
    let mut c = qualify(ctx, &gpu, &next, POSES[1], Case::Raking)?;
    capture(POSES[1], &next, Case::Raking)?;
    let after = nonlight_bytes(ctx, &gpu)?;
    if prior != after || b.water_xy != c.water_xy || (b.water_rgb[2] - c.water_rgb[2]).abs() < 0.5 {
        return Err("unmatched fixed-camera relight or no observed linear light response".into());
    }
    c.unchanged = Some(after.len());
    Ok(([a, b, c], captures))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, native::create_device};
    #[test]
    fn wet_receipt_rejects_mixed_light_wrong_water_and_clipped_radiance() {
        let (device, ctx, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let gpu =
            Gpu::for_scene(&device, NonZeroU64::new(2).unwrap(), SceneSet::WithWater).unwrap();
        let slot = DepthSlot::new(&device).unwrap();
        let _reset = Reset(&ctx);
        let fresh = || {
            gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
                .unwrap()
        };
        let check = || qualify(&ctx, &gpu, &slot, POSES[0], Case::Key);
        let other = DepthSlot::new(&device).unwrap();
        gpu.draw_inner(&ctx, 0, &other, None, Some(Case::Key))
            .unwrap();
        fresh();
        check().unwrap();
        // Both depth resources were genuinely rendered with the same generation/frame. Only the
        // specific one used for this set of MRTs is a valid current-frame attachment.
        assert!(
            matches!(qualify(&ctx,&gpu,&other,POSES[0],Case::Key),Err(e) if e.contains("mixed"))
        );
        assert!(
            matches!(qualify(&ctx,&gpu,&slot,POSES[0],Case::Raking),Err(e) if e.contains("mixed"))
        );
        let o = gpu.lit.as_ref().unwrap();
        // SAFETY: intentionally corrupt only the mask, then only HDR, of this isolated device.
        // Targets are no longer bound after draw_inner; corresponding staging is not mapped.
        unsafe {
            ctx.ClearRenderTargetView(&o.mask.view, &[0.; 4]);
            ctx.CopyResource(&o.mask.read, &o.mask.gpu);
        }
        assert!(matches!(check(),Err(e) if e.contains("water mask")));
        fresh();
        check().unwrap();
        unsafe {
            ctx.ClearRenderTargetView(&o.hdr.view, &[1.; 4]);
            ctx.CopyResource(&o.hdr.read, &o.hdr.gpu);
        }
        assert!(matches!(check(),Err(e) if e.contains("HDR")));
    }
    #[test]
    fn native_display_export_refuses_previous_submission_of_same_frame_and_lamp() {
        let (device, ctx, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let gpu = Gpu::for_scene(&device, NonZeroU64::MIN, SceneSet::WithWater).unwrap();
        let slot = DepthSlot::new(&device).unwrap();
        let source = &gpu.lit.as_ref().unwrap().hdr;
        let mut pass =
            crate::native::preview::Pass::new(&device, &ctx, gpu.generation, &source.gpu, true)
                .unwrap();
        let req = inputs::request(&gpu, POSES[0]);
        let draw = || {
            gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
                .unwrap()
        };
        let packet =
            || inputs::FrameInputs::acquire(&gpu, &slot, POSES[0], Case::Key, req).unwrap();
        draw();
        let first = packet();
        use crate::native::preview::Export;
        fn display(result: Export<'_>) -> Result<crate::export_scene::Captured, String> {
            match result {
                Export::Display(pixels) => Ok(pixels),
                Export::Original(_) => Err("expected display output".into()),
            }
        }
        let (other_device, other_ctx, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let other_gpu = Gpu::for_scene(&other_device, gpu.generation, SceneSet::WithWater).unwrap();
        let other_source = &other_gpu.lit.as_ref().unwrap().hdr.gpu;
        let mut other_pass = crate::native::preview::Pass::new(
            &other_device,
            &other_ctx,
            gpu.generation,
            other_source,
            true,
        )
        .unwrap();
        assert!(
            matches!(other_pass.with_export(&ctx,&first,req,true,display),Err(e) if e.contains("another device"))
        );
        let hdr_bytes = || {
            // Test-only independent witness; the source is initialized and not an OM output.
            unsafe {
                ctx.CopyResource(&source.read, &source.gpu);
            }
            let mut bytes = Vec::new();
            ReadMap::new(&ctx, &source.read)
                .unwrap()
                .rows_for_format(SIZE, DXGI_FORMAT_R32G32B32A32_FLOAT, |_, row| {
                    bytes.extend_from_slice(row);
                    Ok(())
                })
                .unwrap();
            bytes
        };
        let input_before = hdr_bytes();
        pass.poison_output();
        let a = pass.with_export(&ctx, &first, req, true, display).unwrap();
        assert_eq!(hdr_bytes(), input_before);
        pass.poison_output();
        let poisoned = pass.output_bytes();
        assert_eq!(poisoned.len(), SIZE.0 as usize * SIZE.1 as usize * 4);
        assert!(
            poisoned
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [255, 0, 255, 255])
        );
        pass.with_export(&ctx, &first, req, false, |result| match result {
            Export::Original(srv) if srv == &source.sample => Ok(()),
            _ => Err("off did not return the original HDR view".into()),
        })
        .unwrap();
        assert_eq!(pass.output_bytes(), poisoned);
        assert_eq!(hdr_bytes(), input_before);
        // Another producer on the same native device and with the same numeric generation is
        // not an import of the plan's authorized source backing.
        let alternate = Gpu::for_scene(&device, gpu.generation, SceneSet::WithWater).unwrap();
        let alternate_depth = DepthSlot::new(&device).unwrap();
        alternate
            .draw_inner(&ctx, 0, &alternate_depth, None, Some(Case::Key))
            .unwrap();
        let foreign_packet =
            inputs::FrameInputs::acquire(&alternate, &alternate_depth, POSES[0], Case::Key, req)
                .unwrap();
        assert!(
            matches!(pass.with_export(&ctx,&foreign_packet,req,true,display),Err(e) if e.contains("exact HDR backing"))
        );
        assert_eq!(pass.output_bytes(), poisoned);
        draw(); // Same camera, logical frame, lamp and physical textures. New content ticket.
        assert!(
            matches!(pass.with_export(&ctx,&first,req,true,display),Err(e) if e.contains("stale frame"))
        );
        assert!(
            matches!(pass.with_export(&ctx,&first,req,false,display),Err(e) if e.contains("stale frame"))
        );
        assert_eq!(pass.output_bytes(), poisoned);
        let b = pass
            .with_export(&ctx, &packet(), req, true, display)
            .unwrap();
        assert_eq!(b.submission, a.submission + 1);
        assert_eq!(b.rgba, a.rgba);
    }
    #[test]
    fn invalid_shader_material_preserves_every_mrt_and_depth_clear_byte() {
        let (device, ctx, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let mut gpu =
            Gpu::for_scene(&device, NonZeroU64::new(2).unwrap(), SceneSet::WithWater).unwrap();
        let slot = DepthSlot::new(&device).unwrap();
        let _reset = Reset(&ctx);
        gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
            .unwrap();
        qualify(&ctx, &gpu, &slot, POSES[0], Case::Key).unwrap();
        // Test-only fault at the shader ABI boundary, after the typed host validation. A nonbinary
        // material value must discard even the native D32 fragment, not just paint a black pixel.
        let mut invalid = Light::KEY.constants(Surface::Water).unwrap();
        invalid[28..32].copy_from_slice(&0.25f32.to_le_bytes());
        let bad = buffer(&device, D3D11_BIND_CONSTANT_BUFFER, &invalid).unwrap();
        gpu.lit.as_mut().unwrap().uniforms[Case::Key.index()] = [bad.clone(), bad.clone(), bad];
        gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
            .unwrap();
        let o = gpu.lit.as_ref().unwrap();
        let zero_rgba = [0u8; 16];
        let zero_mask = [0u8; 4];
        let far = 1f32.to_le_bytes();
        let sky: Vec<u8> = CLEAR_SKY.iter().flat_map(|f| f.to_le_bytes()).collect();
        for (tex, fmt, clear) in [
            (
                &gpu.normal.read,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                &zero_rgba[..],
            ),
            (&gpu.motion.read, DXGI_FORMAT_R32G32B32A32_FLOAT, &zero_rgba),
            (&o.hdr.read, DXGI_FORMAT_R32G32B32A32_FLOAT, &sky),
            (&o.mask.read, DXGI_FORMAT_R32_UINT, &zero_mask),
            (&o.depth_read, DXGI_FORMAT_R32_TYPELESS, &far),
        ] {
            let mut checked = 0usize;
            ReadMap::new(&ctx, tex)
                .unwrap()
                .rows_for_format(SIZE, fmt, |y, row| {
                    for (x, p) in row.chunks_exact(clear.len()).enumerate() {
                        if p != clear {
                            return Err(format!("invalid material wrote at ({x},{y}) in {fmt:?}"));
                        }
                        checked += 1;
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(checked, SIZE.0 as usize * SIZE.1 as usize);
        }
    }
}
