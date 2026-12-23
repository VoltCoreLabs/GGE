//! Geometry/color/depth proof on this process's D3D11 device; no external assets at runtime.
use super::{ReadMap, checked, descriptor, output, texture, view};
use crate::scene_model::{Layer, SIZE, STEPS, Step, mesh_bytes};
use windows::{
    Win32::Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D11::*, Dxgi::Common::*,
    },
    core::{PCSTR, s},
};

const MANIFEST: &[u8] = include_bytes!("../../../../shaders/scene/depth-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../../shaders/scene/depth-sm5/scene_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../../shaders/scene/depth-sm5/scene_color_ps.dxbc");

pub(super) struct Pipeline {
    layout: ID3D11InputLayout,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    geometry: ID3D11Buffer,
    uniforms: [ID3D11Buffer; 2],
    depth: ID3D11DepthStencilState,
    raster: ID3D11RasterizerState,
}

pub(super) fn buffer(
    device: &ID3D11Device,
    bind: D3D11_BIND_FLAG,
    data: &[u8],
) -> Result<ID3D11Buffer, String> {
    let count = u32::try_from(data.len()).map_err(|_| "buffer size overflow")?;
    if count == 0 || (bind == D3D11_BIND_CONSTANT_BUFFER && count % 16 != 0) {
        return Err("invalid scene buffer size".into());
    }
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: count,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        ..Default::default()
    };
    let mut result = None;
    // SAFETY: exactly ByteWidth initialized bytes, live during CreateBuffer's immediate copy.
    checked("CreateBuffer(scene)", unsafe {
        device.CreateBuffer(&desc, Some(&init), Some(&mut result))
    })?;
    output(result, "CreateBuffer(scene)")
}

fn element(name: PCSTR, format: DXGI_FORMAT, offset: u32) -> D3D11_INPUT_ELEMENT_DESC {
    D3D11_INPUT_ELEMENT_DESC {
        SemanticName: name,
        Format: format,
        AlignedByteOffset: offset,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        ..Default::default()
    }
}

/// Exact input semantics consumed by each packaged vertex shader (shared 40-byte VB).
pub(super) enum VertexSignature {
    PositionNormalColor,
    PositionNormal,
}
impl Pipeline {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let pack = gge_shader_pack::verify_scene_depth_slices(MANIFEST, VS, PS)
            .map_err(|e| format!("embedded scene shader bundle: {e}"))?;
        Self::from_abi(
            device,
            pack.scene_vs,
            pack.scene_color_ps,
            VertexSignature::PositionNormalColor,
            &mesh_bytes(),
            [STEPS[0].uniform().bytes(), STEPS[1].uniform().bytes()],
        )
    }

    pub(super) fn from_abi(
        device: &ID3D11Device,
        vs_bytes: &[u8],
        ps_bytes: &[u8],
        signature: VertexSignature,
        vertices: &[u8],
        constants: [[u8; 144]; 2],
    ) -> Result<Self, String> {
        let (mut vs, mut ps, mut layout, mut depth, mut raster) = (None, None, None, None, None);
        let attributes = [
            element(s!("POSITION"), DXGI_FORMAT_R32G32B32_FLOAT, 0),
            element(s!("NORMAL"), DXGI_FORMAT_R32G32B32_FLOAT, 12),
            element(s!("COLOR"), DXGI_FORMAT_R32G32B32A32_FLOAT, 24),
        ];
        let attributes: &[_] = match signature {
            VertexSignature::PositionNormalColor => &attributes,
            VertexSignature::PositionNormal => &attributes[..2],
        };
        let stencil = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_KEEP,
            StencilFunc: D3D11_COMPARISON_ALWAYS,
        };
        let depth_desc = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D11_COMPARISON_LESS,
            FrontFace: stencil,
            BackFace: stencil,
            ..Default::default()
        };
        let rs = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        // SAFETY: verified embedded DXBC slices, static NUL-terminated input names and typed
        // descriptors are live for synchronous creation. COM out slots are owned by this process.
        unsafe {
            checked(
                "CreateVertexShader(scene)",
                device.CreateVertexShader(vs_bytes, None::<&ID3D11ClassLinkage>, Some(&mut vs)),
            )?;
            checked(
                "CreatePixelShader(scene)",
                device.CreatePixelShader(ps_bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps)),
            )?;
            checked(
                "CreateInputLayout(scene)",
                device.CreateInputLayout(attributes, vs_bytes, Some(&mut layout)),
            )?;
            checked(
                "CreateDepthStencilState(scene)",
                device.CreateDepthStencilState(&depth_desc, Some(&mut depth)),
            )?;
            checked(
                "CreateRasterizerState(scene)",
                device.CreateRasterizerState(&rs, Some(&mut raster)),
            )?;
        }
        Ok(Self {
            vs: output(vs, "scene VS")?,
            ps: output(ps, "scene PS")?,
            layout: output(layout, "scene layout")?,
            depth: output(depth, "scene depth state")?,
            raster: output(raster, "scene raster state")?,
            geometry: buffer(device, D3D11_BIND_VERTEX_BUFFER, vertices)?,
            uniforms: [
                buffer(device, D3D11_BIND_CONSTANT_BUFFER, &constants[0])?,
                buffer(device, D3D11_BIND_CONSTANT_BUFFER, &constants[1])?,
            ],
        })
    }
}

impl Pipeline {
    pub(super) fn bind(&self, context: &ID3D11DeviceContext, index: usize) {
        let vertex = [Some(self.geometry.clone())];
        let (strides, offsets) = ([40u32], [0u32]);
        let viewport = D3D11_VIEWPORT {
            Width: SIZE.0 as f32,
            Height: SIZE.1 as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        // SAFETY: all private state/resources from this same live D3D11 device. IA arrays each contain one
        // valid element, constant-buffer index comes from the fixed two-step fixture. VB holds 9 vertices.
        // Unbind outputs before copying them to matching unmapped staging resources.
        unsafe {
            context.IASetInputLayout(&self.layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetVertexBuffers(
                0,
                1,
                Some(vertex.as_ptr()),
                Some(strides.as_ptr()),
                Some(offsets.as_ptr()),
            );
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.uniforms[index].clone())]));
            context.RSSetState(&self.raster);
            context.RSSetViewports(Some(&[viewport]));
            context.OMSetDepthStencilState(&self.depth, 0);
        }
    }
    pub(super) fn bind_pixel_constants(&self, context: &ID3D11DeviceContext, index: usize) {
        // SAFETY: fixed two-step fixture index; matching ABI immutable buffer is live.
        unsafe { context.PSSetConstantBuffers(0, Some(&[Some(self.uniforms[index].clone())])) }
    }
}

struct Targets {
    color: ID3D11Texture2D,
    color_view: ID3D11RenderTargetView,
    color_staging: ID3D11Texture2D,
    depth: ID3D11Texture2D,
    depth_view: ID3D11DepthStencilView,
    depth_staging: ID3D11Texture2D,
}
impl Targets {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let color_desc = descriptor(SIZE.0, SIZE.1);
        let color = texture(device, &color_desc)?;
        let color_view = view(device, &color)?;
        let depth_desc = D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
            ..color_desc
        };
        let depth = texture(device, &depth_desc)?;
        let depth_view_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
            },
            ..Default::default()
        };
        let mut dsv = None;
        // SAFETY: R32 typeless depth-bindable 2D and compatible D32 single-mip view from same device.
        checked("CreateDepthStencilView(scene)", unsafe {
            device.CreateDepthStencilView(&depth, Some(&depth_view_desc), Some(&mut dsv))
        })?;
        let staging = |desc| {
            texture(
                device,
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..desc
                },
            )
        };
        Ok(Self {
            color,
            color_view,
            depth,
            depth_view: output(dsv, "scene DSV")?,
            color_staging: staging(color_desc)?,
            depth_staging: staging(depth_desc)?,
        })
    }
}

pub(super) struct Reset<'a>(pub(super) &'a ID3D11DeviceContext);
impl Drop for Reset<'_> {
    fn drop(&mut self) {
        // SAFETY: only this fixture owns the immediate context. No host/game state to preserve.
        unsafe { self.0.ClearState() }
    }
}

pub(super) struct Receipt {
    pub(super) step: Step,
    pub(super) counts: [u32; 3],
    pub(super) witness_rgba: [u8; 4],
    pub(super) witness_depth: f32,
}

fn draw(context: &ID3D11DeviceContext, p: &Pipeline, t: &Targets, index: usize) {
    p.bind(context, index);
    // SAFETY: all bound targets belong to this same owned fixture and have matching extents.
    unsafe {
        context.OMSetRenderTargets(Some(&[Some(t.color_view.clone())]), &t.depth_view);
        context.ClearRenderTargetView(&t.color_view, &[0., 0., 0., 1.]);
        context.ClearDepthStencilView(&t.depth_view, D3D11_CLEAR_DEPTH.0, 1.0, 0);
        context.Draw(3, 0);
        context.Draw(6, 3);
        context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        context.CopyResource(&t.color_staging, &t.color);
        context.CopyResource(&t.depth_staging, &t.depth);
    }
}

fn validate(
    context: &ID3D11DeviceContext,
    targets: &Targets,
    step: Step,
) -> Result<Receipt, String> {
    let mut counts = [0u32; 3];
    let (mut witness_rgba, mut witness_depth) = (None, None);
    ReadMap::new(context, &targets.color_staging)?.rows(SIZE, |y, row| {
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            if let Some(layer) = step.expected(x as u32, y) {
                if (x, y) == (38, 32) {
                    witness_rgba = Some(*pixel);
                }
                if *pixel != layer.rgba() {
                    return Err(format!(
                        "scene frame {} RGBA ({x},{y}) expected {layer:?}, got {pixel:?}",
                        step.id
                    ));
                }
                counts[match layer {
                    Layer::Clear => 0,
                    Layer::Near => 1,
                    Layer::Far => 2,
                }] += 1;
            }
        }
        Ok(())
    })?;
    if counts.iter().sum::<u32>() < 3000 || counts.contains(&0) {
        return Err("insufficient interior coverage in scene oracle".into());
    }
    ReadMap::new(context, &targets.depth_staging)?.rows_for_format(
        SIZE,
        DXGI_FORMAT_R32_TYPELESS,
        |y, row| {
            for (x, raw) in row.as_chunks::<4>().0.iter().enumerate() {
                if let Some(layer) = step.expected(x as u32, y) {
                    let depth = f32::from_le_bytes(*raw);
                    if (x, y) == (38, 32) {
                        witness_depth = Some(depth);
                    }
                    if !depth.is_finite() || (depth - layer.d32()).abs() > 2.0e-5 {
                        return Err(format!(
                            "scene frame {} D32 ({x},{y}) expected {}, got {depth}",
                            step.id,
                            layer.d32()
                        ));
                    }
                }
            }
            Ok(())
        },
    )?;
    Ok(Receipt {
        step,
        counts,
        witness_rgba: witness_rgba.ok_or("occlusion color witness missing")?,
        witness_depth: witness_depth.ok_or("occlusion depth witness missing")?,
    })
}

pub(super) fn exercise(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
) -> Result<Vec<Receipt>, String> {
    let p = Pipeline::new(device)?;
    let t = Targets::new(device)?;
    let _reset = Reset(context);
    let mut receipts = Vec::with_capacity(STEPS.len());
    for (index, step) in STEPS.into_iter().enumerate() {
        draw(context, &p, &t, index);
        receipts.push(validate(context, &t, step)?);
    }
    Ok(receipts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, native::create_device};

    #[test]
    fn real_warp_readback_rejects_stale_camera_wrong_occlusion_and_bad_depth() {
        let options = Options {
            warp: true,
            ..Default::default()
        };
        let (device, context, _) = create_device(&options).unwrap();
        let mut p = Pipeline::new(&device).unwrap();
        let t = Targets::new(&device).unwrap();
        let _reset = Reset(&context);
        draw(&context, &p, &t, 0);
        assert!(validate(&context, &t, STEPS[0]).is_ok());
        assert!(matches!(validate(&context,&t,STEPS[1]),Err(e) if e.contains(" RGBA ")));
        // SAFETY: deliberately replace only this private test scene's real depth with its far
        // clear value. Color remains correct, so this must fail the separate D32 oracle.
        unsafe {
            context.ClearDepthStencilView(&t.depth_view, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            context.CopyResource(&t.depth_staging, &t.depth);
        }
        assert!(matches!(validate(&context,&t,STEPS[0]),Err(e) if e.contains(" D32 ")));
        let mut desc = D3D11_DEPTH_STENCIL_DESC::default();
        // SAFETY: live test-owned state and typed temporary descriptor/out slot.
        unsafe { p.depth.GetDesc(&mut desc) };
        desc.DepthFunc = D3D11_COMPARISON_ALWAYS;
        let mut wrong = None;
        unsafe { device.CreateDepthStencilState(&desc, Some(&mut wrong)) }.unwrap();
        p.depth = wrong.unwrap();
        draw(&context, &p, &t, 0);
        assert!(matches!(validate(&context,&t,STEPS[0]),Err(e) if e.contains(" RGBA ")));
    }
}
