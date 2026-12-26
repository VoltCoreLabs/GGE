//! Exact private immutable atlas for the explicit owned display-linear LUT.
//! Numeric data and owner color-space authority are separate; an arbitrary
//! same-shaped resource cannot stand in for the selected atlas.
use super::*;
use std::{marker::PhantomData, rc::Rc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorLutError {
    Epoch,
    Grid,
    Identity,
    Native(i32),
    MissingObject,
    Submission,
}
fn n<T>(r: windows::core::Result<T>) -> Result<T, ColorLutError> {
    r.map_err(|e| ColorLutError::Native(e.code().0))
}
/// Exact immutable SRV-only F4 atlas, scoped to one owned graph epoch and
/// actual native device. Not a generic public GPU texture constructor.
pub struct ColorLutAtlas {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    device: IUnknown,
    epoch: GraphEpoch,
    edge: u32,
    _thread: PhantomData<Rc<()>>,
}
impl ColorLutAtlas {
    /// # Safety
    /// Actual legitimate owned device/epoch. The owner must use the exact
    /// validated numeric atlas from its selected explicit display-linear
    /// LUT, not infer a color space from coefficients or texture format.
    /// No arbitrary mutable atlas or external GPU writes are admitted.
    pub unsafe fn new(
        device: &ID3D11Device,
        epoch: GraphEpoch,
        edge: u32,
        pixels: &[[f32; 4]],
    ) -> Result<Self, ColorLutError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(ColorLutError::Epoch);
        }
        if !(2..=33).contains(&edge) || pixels.len() != (edge * edge * edge) as usize {
            return Err(ColorLutError::Grid);
        }
        // Canonical positive finite unit RGB and reserved +0, raw under DAZ.
        let denom = (edge - 1) as f32;
        let mut identity_grid = true;
        for (i, p) in pixels.iter().enumerate() {
            let raw = p.map(f32::to_bits);
            if raw[..3].iter().any(|&v| v > 1f32.to_bits()) || raw[3] != 0 {
                return Err(ColorLutError::Grid);
            }
            let i = i as u32;
            let grid = [
                (i % edge) as f32 / denom,
                ((i / edge) % edge) as f32 / denom,
                (i / (edge * edge)) as f32 / denom,
                0.,
            ];
            identity_grid &= raw == grid.map(f32::to_bits);
        }
        // An identity is an Original route; even accidental native construction
        // refuses before device allocation.
        if identity_grid {
            return Err(ColorLutError::Identity);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let width = edge * edge;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: edge,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 16,
            SysMemSlicePitch: width * edge * 16,
        };
        let mut texture = None;
        // Exact full bounded initialization. Immutable resources have no
        // writable native view and no later owner UpdateSubresource.
        n(unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) })?;
        let texture = texture.ok_or(ColorLutError::MissingObject)?;
        let mut srv = None;
        n(unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv)) })?;
        let srv = srv.ok_or(ColorLutError::MissingObject)?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        Ok(Self {
            texture,
            srv,
            device: n(device.cast())?,
            epoch,
            edge,
            _thread: PhantomData,
        })
    }
    pub fn shape(&self) -> Shape {
        Shape {
            width: self.edge * self.edge,
            height: self.edge,
            samples: 1,
            format: Format::Rgba32Float,
            domain: Domain::DisplayLutAtlas,
        }
    }
    /// Loan only the actual private immutable views; the executor rechecks
    /// the exact registered backing/epoch/submission before admission.
    pub fn binding(
        &self,
        id: ResourceId,
        backing: u64,
        submission: u64,
    ) -> Result<NativeBinding<'_>, ColorLutError> {
        if backing == 0 || submission == 0 {
            return Err(ColorLutError::Submission);
        }
        Ok(NativeBinding {
            id,
            declared_backing: Some(backing),
            source: Source::Input {
                texture: &self.texture,
                srv: &self.srv,
                producer_epoch: self.epoch,
                producer_submission: submission,
            },
        })
    }
}
/// Fixed verified first-party shader, no class, sampler or constant-buffer
/// bindings. Exact immutable atlas is registered when the graph is attached.
#[derive(Clone, Copy)]
pub struct ColorLutRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub atlas: &'a ColorLutAtlas,
}
pub(super) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    atlas_id: ResourceId,
    atlas: &'a ColorLutAtlas,
}
impl Registration<'_> {
    pub(super) fn check_binding(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        resources: &[NativeBinding<'_>],
    ) -> Result<(), GraphError> {
        if plan != self.plan {
            return Ok(());
        }
        let error = GraphError::InvalidColorLutAtlas(self.plan, self.pass);
        let b = resources
            .iter()
            .find(|r| r.id == self.atlas_id)
            .ok_or(error)?;
        let Source::Input {
            texture,
            srv,
            producer_epoch,
            producer_submission,
        } = b.source
        else {
            return Err(error);
        };
        if submission == 0
            || epoch != self.atlas.epoch
            || producer_epoch != epoch
            || producer_submission != submission
            || !same(texture, &self.atlas.texture)?
            || !same(srv, &self.atlas.srv)?
        {
            return Err(error);
        }
        Ok(())
    }
}
pub(super) fn check_recipe<'a>(
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: ColorLutRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [source, atlas, out] = pass.ports() else {
        return Err(error);
    };
    let [w, h] = [source.shape.width, source.shape.height];
    if r.atlas.epoch != epoch
        || identity(device)? != r.atlas.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || atlas.shape != r.atlas.shape()
        || source.shape != out.shape
        || source.shape.domain != Domain::DisplayLinearRec709
        || source.shape.format != Format::Rgba32Float
        || source.shape.samples != 1
        || !(1..=4096).contains(&w)
        || !(1..=4096).contains(&h)
        || w.checked_mul(h).is_none_or(|n| n > 262144)
    {
        return Err(error);
    }
    for (p, role) in [
        (source, PortRole::Read),
        (atlas, PortRole::Read),
        (out, PortRole::Write),
    ] {
        let storage = plan
            .resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage);
        let ok = match role {
            PortRole::Read => matches!(storage, Some(Storage::Input { .. })),
            PortRole::Write => matches!(storage, Some(Storage::Transient | Storage::Retained)),
        };
        if p.role != role || !ok {
            return Err(error);
        }
    }
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants: &[],
            samplers: &[],
            threads: [8, 8],
        },
        [w.div_ceil(8), h.div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            atlas_id: atlas.id,
            atlas: r.atlas,
        },
    ))
}
