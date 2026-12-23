//! Independent, original auxiliary-buffer scene. These are synthetic inputs, never a game G-buffer.
pub(super) mod lit;
use super::{
    ReadMap, checked, descriptor, output,
    scene::{Pipeline, Reset, VertexSignature},
    texture, view,
};
use crate::{
    scene_model::SIZE,
    surface_model::{POSES, Pose, Reason, SceneSet, Surface, expected_for, mesh_for},
};
use std::{cell::Cell, num::NonZeroU64};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

const MANIFEST: &[u8] = include_bytes!("../../../../shaders/scene/surface-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../../shaders/scene/surface-sm5/surface_vs.dxbc");
const PS_FIRST: &[u8] =
    include_bytes!("../../../../shaders/scene/surface-sm5/surface_no_history_ps.dxbc");
const PS_PREV: &[u8] =
    include_bytes!("../../../../shaders/scene/surface-sm5/surface_history_ps.dxbc");

struct Target {
    gpu: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    sample: ID3D11ShaderResourceView,
    read: ID3D11Texture2D,
}
impl Target {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        Self::with_format(device, DXGI_FORMAT_R32G32B32A32_FLOAT)
    }
    fn with_format(device: &ID3D11Device, format: DXGI_FORMAT) -> Result<Self, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Format: format,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..descriptor(SIZE.0, SIZE.1)
        };
        let gpu = texture(device, &desc)?;
        let view = view(device, &gpu)?;
        let sample = sample_view(device, &gpu, format)?;
        let read = texture(
            device,
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            },
        )?;
        Ok(Self {
            gpu,
            view,
            sample,
            read,
        })
    }
}

type Stamp = crate::frame_model::Key;

/// Every published input is a real single-mip texture view, never an RTV relabelled as sampleable.
fn sample_view(
    device: &ID3D11Device,
    tex: &ID3D11Texture2D,
    fmt: DXGI_FORMAT,
) -> Result<ID3D11ShaderResourceView, String> {
    let d = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: fmt,
        ViewDimension: windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
            },
        },
    };
    let mut result = None;
    // SAFETY: the owner creates sampleable textures with one mip/slice; the supplied typed
    // formats match their storage. Both descriptor and COM out slot live through synchronous creation.
    checked("CreateShaderResourceView(frame input)", unsafe {
        device.CreateShaderResourceView(tex, Some(&d), Some(&mut result))
    })?;
    output(result, "frame input SRV")
}

struct DepthSlot {
    // Set on this particular resource only after its draw is submitted to the owned immediate context.
    submitted: Cell<Option<Stamp>>,
    resource: ID3D11Texture2D,
    dsv: ID3D11DepthStencilView,
    srv: ID3D11ShaderResourceView,
}
impl DepthSlot {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            BindFlags: (D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..descriptor(SIZE.0, SIZE.1)
        };
        let resource = texture(device, &desc)?;
        let dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
            },
            ..Default::default()
        };
        let mut dsv = None;
        let srv = sample_view(device, &resource, DXGI_FORMAT_R32_FLOAT)?;
        // SAFETY: owned R32 typeless texture, one mip and array slice. Both typed views
        // are compatible; the same slot is never bound for depth writing and sampling at once.
        unsafe {
            checked(
                "surface D32 DSV",
                device.CreateDepthStencilView(&resource, Some(&dsv_desc), Some(&mut dsv)),
            )?;
        }
        Ok(Self {
            submitted: Cell::new(None),
            resource,
            dsv: output(dsv, "surface DSV")?,
            srv,
        })
    }
}

struct Gpu {
    set: SceneSet,
    lit: Option<lit::Outputs>,
    generation: NonZeroU64,
    pipe: Pipeline,
    history_ps: ID3D11PixelShader,
    normal: Target,
    motion: Target,
}
impl Gpu {
    fn new(device: &ID3D11Device, generation: NonZeroU64) -> Result<Self, String> {
        Self::for_scene(device, generation, SceneSet::Dry)
    }
    fn for_scene(
        device: &ID3D11Device,
        generation: NonZeroU64,
        set: SceneSet,
    ) -> Result<Self, String> {
        let pack = gge_shader_pack::verify_surface_motion_slices(MANIFEST, VS, PS_FIRST, PS_PREV)
            .map_err(|e| format!("embedded surface-motion bundle: {e}"))?;
        let (first_bytes, history_bytes) = match set {
            SceneSet::Dry => (pack.surface_no_history_ps, pack.surface_history_ps),
            SceneSet::WithWater => lit::programs()?,
        };
        let lit = (set == SceneSet::WithWater)
            .then(|| lit::Outputs::new(device))
            .transpose()?;
        let pipe = Pipeline::from_abi(
            device,
            pack.surface_vs,
            first_bytes,
            VertexSignature::PositionNormal,
            &mesh_for(set),
            [POSES[0].uniform().bytes(), POSES[1].uniform().bytes()],
        )?;
        let mut ps = None;
        // SAFETY: owned, verified PS bytecode and live COM out slot; no runtime shader compiler.
        checked("surface history PS", unsafe {
            device.CreatePixelShader(history_bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
        })?;
        Ok(Self {
            generation,
            set,
            lit,
            pipe,
            history_ps: output(ps, "surface history PS")?,
            normal: Target::new(device)?,
            motion: Target::new(device)?,
        })
    }

    /// Every synchronous draw/readback belongs to this specific device's immediate context.
    /// A deferred context can share its device but would only record CopyResource commands.
    fn immediate_device(&self, ctx: &ID3D11DeviceContext) -> Result<ID3D11Device, String> {
        use windows::core::{IUnknown, Interface};
        // SAFETY: all queried COM objects are live; getters return owned references.
        let owner = unsafe { self.normal.gpu.GetDevice() }
            .map_err(|e| format!("frame texture device: {e}"))?;
        let supplied =
            unsafe { ctx.GetDevice() }.map_err(|e| format!("frame context device: {e}"))?;
        if owner != supplied {
            return Err("different native device for frame input".into());
        }
        if unsafe { ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err("frame requires its owned immediate context".into());
        }
        let immediate = unsafe { owner.GetImmediateContext() }
            .map_err(|e| format!("owned immediate context: {e}"))?;
        let known = immediate
            .cast::<IUnknown>()
            .map_err(|e| format!("immediate identity: {e}"))?;
        let actual = ctx
            .cast::<IUnknown>()
            .map_err(|e| format!("caller context identity: {e}"))?;
        if known != actual {
            return Err("frame requires its owned immediate context identity".into());
        }
        Ok(owner)
    }
    fn draw(
        &self,
        context: &ID3D11DeviceContext,
        index: usize,
        current: &DepthSlot,
        previous: Option<&DepthSlot>,
    ) -> Result<(), String> {
        self.draw_inner(context, index, current, previous, None)
    }
    fn draw_inner(
        &self,
        context: &ID3D11DeviceContext,
        index: usize,
        current: &DepthSlot,
        previous: Option<&DepthSlot>,
        light: Option<lit::Case>,
    ) -> Result<(), String> {
        self.immediate_device(context)?;
        if self.lit.is_some() != light.is_some() {
            return Err("lighting configuration does not match fixture".into());
        }
        let lighting = self.lit.as_ref().zip(light);
        let pose = *POSES
            .get(index)
            .ok_or("surface pose index outside fixture")?;
        if pose.previous.is_some() != previous.is_some() {
            return Err("missing or unexpected surface history".into());
        }
        if let Some(prev) = previous {
            if prev.resource == current.resource {
                return Err("current DSV aliases previous depth SRV".into());
            }
            // A caller cannot turn an empty, stale or unrelated resource into valid history
            // merely by attaching the expected frame number to it.
            let stamp = prev
                .submitted
                .get()
                .ok_or("previous depth slot has no submitted frame")?;
            if stamp.generation != self.generation
                || Some(stamp.frame) != pose.previous.map(|p| p.0)
            {
                return Err("unexpected surface history generation or frame ID".into());
            }
            let mut actual = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: this live resource is the sole source of prev.srv, created together above.
            unsafe { prev.resource.GetDesc(&mut actual) };
            if (actual.Width, actual.Height) != SIZE
                || actual.Format != DXGI_FORMAT_R32_TYPELESS
                || actual.SampleDesc.Count != 1
            {
                return Err(
                    "previous depth dimensions or encoding do not match current pose".into(),
                );
            }
        }
        let targets = [
            Some(self.normal.view.clone()),
            Some(self.motion.view.clone()),
            lighting.map(|(o, _)| o.hdr.view.clone()),
            lighting.map(|(o, _)| o.mask.view.clone()),
        ];
        let count = if lighting.is_some() { 4 } else { 2 };
        if let Some((o, _)) = lighting {
            o.invalidate()?;
        }
        current.submitted.set(None);
        self.pipe.bind(context, index);
        self.pipe.bind_pixel_constants(context, index);
        // SAFETY: these two/four distinct same-size MRTs are owned by this device. First-pass shader has
        // no history SRV in its signature. On the second pass prev is a separately allocated,
        // completed first-frame depth, never the active DSV. Clear all owned bindings before copies.
        unsafe {
            context.PSSetShaderResources(0, Some(&[previous.map(|d| d.srv.clone())]));
            if previous.is_some() {
                context.PSSetShader(&self.history_ps, None);
            }
            context.OMSetRenderTargets(Some(&targets[..count]), &current.dsv);
            context.ClearRenderTargetView(&self.normal.view, &[0.; 4]);
            context.ClearRenderTargetView(&self.motion.view, &[0.; 4]);
            context.ClearDepthStencilView(&current.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            if let Some((o, case)) = lighting {
                o.clear_and_draw(context, case);
            } else {
                context.Draw(3, 0);
                context.Draw(6, 3);
            }
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.PSSetShaderResources(0, Some(&[None]));
            if lighting.is_none() {
                context.CopyResource(&self.normal.read, &self.normal.gpu);
                context.CopyResource(&self.motion.read, &self.motion.gpu);
            }
        }
        let stamp = Stamp {
            generation: self.generation,
            frame: pose.id,
        };
        if let Some((o, case)) = lighting {
            o.record(current, stamp, case)?;
        }
        current.submitted.set(Some(stamp));
        if let Some((o, case)) = lighting
            && let Err(error) = lit::stage_inputs(context, self, current, pose, case)
        {
            o.invalidate()?;
            current.submitted.set(None);
            return Err(error);
        }
        Ok(())
    }
}

pub(super) struct Receipt {
    pub(super) id: u64,
    pub(super) previous_id: Option<u64>,
    pub(super) generation: NonZeroU64,
    pub(super) histogram: [u32; 5],
    pub(super) tilt: [f32; 4],
    pub(super) panel: [f32; 4],
}
pub(super) fn texel(raw: &[u8; 16]) -> [f32; 4] {
    let chunks = raw.as_chunks::<4>().0;
    std::array::from_fn(|i| f32::from_le_bytes(chunks[i]))
}

fn validate(context: &ID3D11DeviceContext, gpu: &Gpu, pose: Pose) -> Result<Receipt, String> {
    let mut histogram = [0u32; 5];
    let (mut tilt, mut panel) = (None, None);
    for (is_normal, target) in [(true, &gpu.normal), (false, &gpu.motion)] {
        ReadMap::new(context, &target.read)?.rows_for_format(
            SIZE,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            |y, row| {
                for (x, raw) in row.as_chunks::<16>().0.iter().enumerate() {
                    let Some(sample) = expected_for(gpu.set, pose, x as u32, y) else {
                        continue;
                    };
                    let got = texel(raw);
                    let reference = if is_normal {
                        sample.normal()
                    } else {
                        sample.motion()
                    };
                    for (i, (a, b)) in got.iter().zip(reference).enumerate() {
                        let epsilon = if is_normal && sample.surface != Surface::Sky && i < 3
                            || !is_normal && i < 2 && sample.reason == Reason::Valid
                        {
                            5.0e-5
                        } else {
                            0.0
                        };
                        if !a.is_finite() || (a - b).abs() > epsilon {
                            return Err(format!(
                                "surface frame {} {} ({x},{y}) expected {reference:?}, got {got:?}",
                                pose.id,
                                if is_normal { "normal" } else { "motion" }
                            ));
                        }
                    }
                    if is_normal && sample.surface == Surface::Facet && tilt.is_none() {
                        tilt = Some(got);
                    }
                    if !is_normal {
                        histogram[sample.reason as usize] += 1;
                        if (x, y) == (12, 30) && sample.surface == Surface::Panel {
                            panel = Some(got);
                        }
                    }
                }
                Ok(())
            },
        )?;
    }
    if histogram.iter().sum::<u32>() < 2800 || histogram[0] < 100 {
        return Err("insufficient interior coverage in surface fixture".into());
    }
    if pose.previous.is_none() && (histogram[1] < 2000 || histogram[2..] != [0, 0, 0]) {
        return Err("first frame did not explicitly reject missing history".into());
    }
    if pose.previous.is_some()
        && (histogram[1] != 0 || histogram[2] < 10 || histogram[3] < 10 || histogram[4] < 1000)
    {
        return Err("surface fixture failed to exercise rejection and valid reprojection".into());
    }
    Ok(Receipt {
        id: pose.id,
        previous_id: pose.previous.map(|v| v.0),
        generation: gpu.generation,
        histogram,
        tilt: tilt.ok_or("no tilted normal read")?,
        panel: panel.ok_or("panel witness absent")?,
    })
}

pub(super) fn exercise(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
) -> Result<Vec<Receipt>, String> {
    let gpu = Gpu::new(device, NonZeroU64::MIN)?;
    let first = DepthSlot::new(device)?;
    let second = DepthSlot::new(device)?;
    let _reset = Reset(context);
    gpu.draw(context, 0, &first, None)?;
    let a = validate(context, &gpu, POSES[0])?;
    gpu.draw(context, 1, &second, Some(&first))?;
    let b = validate(context, &gpu, POSES[1])?;
    Ok(vec![a, b])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, native::create_device};
    #[test]
    fn native_motion_rejects_stale_bindings_and_wrong_previous_depth() {
        let (device, context, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let gpu = Gpu::new(&device, NonZeroU64::MIN).unwrap();
        let old = Gpu::new(&device, NonZeroU64::new(2).unwrap()).unwrap();
        let empty = DepthSlot::new(&device).unwrap();
        let first = DepthSlot::new(&device).unwrap();
        let next = DepthSlot::new(&device).unwrap();
        let _reset = Reset(&context);
        gpu.draw(&context, 0, &first, None).unwrap();
        assert!(validate(&context, &gpu, POSES[0]).is_ok());
        assert!(
            gpu.draw(&context, 1, &next, None)
                .unwrap_err()
                .contains("missing")
        );
        assert!(
            gpu.draw(&context, 1, &next, Some(&empty))
                .unwrap_err()
                .contains("no submitted")
        );
        old.draw(&context, 0, &empty, None).unwrap();
        assert!(
            gpu.draw(&context, 1, &next, Some(&empty))
                .unwrap_err()
                .contains("generation or frame ID")
        );
        assert!(
            gpu.draw(&context, 1, &first, Some(&first))
                .unwrap_err()
                .contains("aliases")
        );
        gpu.draw(&context, 1, &next, Some(&first)).unwrap();
        assert!(validate(&context, &gpu, POSES[1]).is_ok());
        // next is now correctly stamped with frame 2 of this generation, not previous frame 1.
        assert!(
            gpu.draw(&context, 1, &empty, Some(&next))
                .unwrap_err()
                .contains("generation or frame ID")
        );
        // SAFETY: deliberate isolated negative: existing first-frame depth becomes all far;
        // only input history changes, so normal continues to be good but motion gate rejects.
        unsafe {
            context.ClearDepthStencilView(&first.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
        }
        gpu.draw(&context, 1, &next, Some(&first)).unwrap();
        assert!(matches!(validate(&context,&gpu,POSES[1]),Err(e) if e.contains(" motion ")));
    }
}
