use super::*;
use gge_shader_pack::{verify_lit_water_bundle, verify_surface_motion_bundle};
use std::path::Path;
use windows::core::s;
// Actual existing light+material PS generates MRT2; the same texture becomes the post SRV.
// One full-view test triangle only. This is not Core's full scene/occlusion test.
pub fn light_target(
    g: &Gpu,
    root: &Path,
    destination: &ID3D11Texture2D,
    lighting: [f32; 12],
) -> R<()> {
    let checked = Gpu::desc(destination);
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    if (
        checked.Width,
        checked.Height,
        checked.Format,
        checked.MipLevels,
        checked.ArraySize,
        checked.SampleDesc.Count,
    ) != (W, H, HDR, 1, 1, 1)
        || checked.BindFlags & bind != bind
    {
        return Err("invalid owned lighting target".into());
    }
    let surface = verify_surface_motion_bundle(&root.join("scene/surface-sm5"))?;
    let lit = verify_lit_water_bundle(&root.join("scene/lit-water-sm5"))?;
    let (vs, ps) = g.stage(&surface.surface_vs, &lit.lit_no_history_ps)?;
    let positions = [[-1., -1., 0.5], [-1., 3., 0.5], [3., -1., 0.5]];
    let mut verts = Vec::new();
    for p in positions {
        verts.extend_from_slice(&p);
        verts.extend_from_slice(&[0., 1., 0., 0., 0., 0., 0.]);
    }
    let vb = g.buf(D3D11_BIND_VERTEX_BUFFER, &bytes(&verts))?;
    let mut matrices = [0f32; 36];
    for offset in [0, 16] {
        for i in [0, 5, 10, 15] {
            matrices[offset + i] = 1.;
        }
    }
    let b0 = g.buf(D3D11_BIND_CONSTANT_BUFFER, &bytes(&matrices))?;
    let b1 = g.buf(D3D11_BIND_CONSTANT_BUFFER, &bytes(&lighting))?;
    let elems =
        [(s!("POSITION"), 0), (s!("NORMAL"), 12)].map(|(name, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            AlignedByteOffset: offset,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        });
    let mut layout = None;
    // SAFETY: static semantic names, verified vertex program and live DXBC storage.
    unsafe {
        g.device
            .CreateInputLayout(&elems, &surface.surface_vs, Some(&mut layout))?
    };
    let layout = take(layout, "layout")?;
    let rt = D3D11_BIND_RENDER_TARGET.0 as u32;
    let surfaces = [
        g.tex(HDR, rt, None)?,
        g.tex(HDR, rt, None)?,
        destination.clone(),
        g.tex(DXGI_FORMAT_R32_UINT, rt, None)?,
    ];
    let rtvs = surfaces
        .iter()
        .map(|t| g.rtv(t).map(Some))
        .collect::<R<Vec<_>>>()?;
    let depth = g.tex(
        DXGI_FORMAT_D32_FLOAT,
        D3D11_BIND_DEPTH_STENCIL.0 as u32,
        None,
    )?;
    let mut dv = None;
    // SAFETY: same private device and extent; default D3D depth state is writable LESS.
    unsafe {
        g.device
            .CreateDepthStencilView(&depth, None, Some(&mut dv))?;
        g.ctx.ClearState()
    };
    let dv = take(dv, "depth view")?;
    g.viewport()?;
    unsafe {
        for v in rtvs.iter().flatten() {
            g.ctx.ClearRenderTargetView(v, &[0., 0., 0., 0.]);
        }
        g.ctx.ClearDepthStencilView(&dv, D3D11_CLEAR_DEPTH.0, 1., 0);
        g.ctx.IASetInputLayout(&layout);
        g.ctx
            .IASetVertexBuffers(0, 1, Some([Some(vb)].as_ptr()), Some(&40u32), Some(&0u32));
        g.ctx.VSSetShader(&vs, None);
        g.ctx.PSSetShader(&ps, None);
        g.ctx.VSSetConstantBuffers(0, Some(&[Some(b0)]));
        g.ctx.PSSetConstantBuffers(1, Some(&[Some(b1)]));
        g.ctx.OMSetRenderTargets(Some(&rtvs), &dv);
        g.ctx.Draw(3, 0);
        g.ctx
            .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        g.ctx.ClearState();
    }
    Ok(())
}
