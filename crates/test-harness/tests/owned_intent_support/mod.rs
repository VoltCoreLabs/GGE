//! Compact shared native qualification for the existing SSR/diffuse fixtures.
//! No game/native authority is minted by the reusable pure intent functions.
use gge_core::execution_plan::{ExportOrigin, GraphEpoch, PlanId, SessionTicket};
use gge_gfx_d3d11::graph_executor::NativeFrameReceipt;
use gge_presets::{BuiltinProfile, EffectQuality, Preset, QualityTier};
use gge_shader_pack::ao;
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{
        Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D, Direct3D11::*,
        Dxgi::Common::DXGI_FORMAT_R32G32B32A32_FLOAT,
    },
    core::{IUnknown, Interface},
};

fn id<T: Interface>(value: &T) -> usize {
    value.cast::<IUnknown>().unwrap().as_raw() as usize
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Owner<const N: usize> {
    device: usize,
    context: usize,
    epoch: GraphEpoch,
    inputs: [[usize; 2]; N],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Stamp<const N: usize> {
    owner: Owner<N>,
    submission: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProofError {
    Foreign,
    Stale,
}
fn qualify(d: &ID3D11Device, t: &ID3D11Texture2D, extent: [u32; 2]) {
    assert_eq!(id(&unsafe { t.GetDevice() }.unwrap()), id(d));
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut desc) };
    assert_eq!(
        (
            [desc.Width, desc.Height],
            desc.MipLevels,
            desc.ArraySize,
            desc.Format,
            desc.SampleDesc.Count,
            desc.SampleDesc.Quality
        ),
        (extent, 1, 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0)
    );
}
impl<const N: usize> Owner<N> {
    pub(super) fn qualify(
        d: &ID3D11Device,
        c: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
        inputs: [(&ID3D11Texture2D, &ID3D11ShaderResourceView); N],
    ) -> Self {
        assert_eq!(id(&unsafe { c.GetDevice() }.unwrap()), id(d));
        let inputs = inputs.map(|(t, srv)| {
            qualify(d, t, extent);
            assert_eq!(id(&unsafe { srv.GetDevice() }.unwrap()), id(d));
            assert_eq!(id(&unsafe { srv.GetResource() }.unwrap()), id(t));
            let mut view = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            unsafe { srv.GetDesc(&mut view) };
            assert_eq!(
                (view.Format, view.ViewDimension),
                (
                    DXGI_FORMAT_R32G32B32A32_FLOAT,
                    D3D11_SRV_DIMENSION_TEXTURE2D
                )
            );
            let range = unsafe { view.Anonymous.Texture2D };
            assert_eq!((range.MostDetailedMip, range.MipLevels), (0, 1));
            [id(t), id(srv)]
        });
        for (i, pair) in inputs.iter().enumerate() {
            assert!(inputs[..i].iter().all(|other| other[0] != pair[0]));
        }
        Self {
            device: id(d),
            context: id(c),
            epoch,
            inputs,
        }
    }
    pub(super) fn stamp(self, submission: u64) -> Stamp<N> {
        Stamp {
            owner: self,
            submission,
        }
    }
    pub(super) fn frame(
        self,
        proof: Stamp<N>,
        submission: u64,
        last: u64,
        extent: [u32; 2],
        projection: ao::Projection,
    ) -> Result<ao::Frame, ProofError> {
        if proof.owner != self {
            return Err(ProofError::Foreign);
        }
        if submission <= last || proof.submission != submission {
            return Err(ProofError::Stale);
        }
        let stamp = NonZeroU64::new(submission).ok_or(ProofError::Stale)?;
        Ok(ao::Frame {
            stamp: ao::Stamp {
                generation: NonZeroU64::new(self.epoch.resource_generation).unwrap(),
                frame: stamp,
                submission: stamp,
            },
            extent,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: submission * 16_000_000,
            camera_cut: true,
            projection,
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.04,
                strength: 1.,
                quality: ao::Quality::Balanced,
            },
        })
    }
}
#[allow(
    clippy::too_many_arguments,
    reason = "explicit actual owner frame and distinct consumer proof"
)]
pub(super) fn consume(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    extent: [u32; 2],
    receipt: &NativeFrameReceipt<'_>,
    epoch: GraphEpoch,
    plan: PlanId,
    submission: u64,
    bypass: bool,
    expected: &ID3D11Texture2D,
    target: &ID3D11Texture2D,
    prior: Option<SessionTicket>,
) -> SessionTicket {
    let logical = receipt.logical();
    assert_eq!(
        (
            logical.epoch(),
            logical.plan(),
            logical.submission(),
            logical.bypass()
        ),
        (epoch, plan, submission, bypass)
    );
    let session = logical.session();
    if let Some(prior) = prior {
        assert_eq!(session, prior);
    }
    assert_eq!(receipt.exports().len(), 1);
    let export = receipt.exports().next().unwrap();
    assert_eq!(export.receipt().submission(), submission);
    assert_eq!(
        export.receipt().origin(),
        if bypass {
            ExportOrigin::OriginalInput
        } else {
            ExportOrigin::DeclaredWrite
        }
    );
    assert_eq!(id(export.texture()), id(expected));
    assert_eq!(
        id(&unsafe { export.srv().GetResource() }.unwrap()),
        id(expected)
    );
    qualify(d, expected, extent);
    qualify(d, target, extent);
    assert_ne!(id(expected), id(target));
    unsafe {
        c.CopyResource(target, expected);
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
    session
}
pub(super) fn preset(
    master: bool,
    reflections: bool,
    ssgi: bool,
    sky: bool,
    q: EffectQuality,
    tier: QualityTier,
) -> Preset {
    let original = Preset::builtin(BuiltinProfile::Natural)
        .unwrap()
        .migrate_v2();
    let mut json: serde_json::Value = serde_json::from_slice(&original.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["reflections"]["enabled"] = serde_json::json!(reflections);
    json["effects"]["reflections"]["quality"] = serde_json::json!(q);
    json["effects"]["ssgi"]["enabled"] = serde_json::json!(ssgi);
    json["effects"]["ssgi"]["quality"] = serde_json::json!(q);
    json["effects"]["skylight"]["enabled"] = serde_json::json!(sky);
    json["quality"]["tier"] = serde_json::json!(tier);
    Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
pub(super) fn raw(pixels: &[[f32; 4]]) -> Vec<[u32; 4]> {
    pixels.iter().map(|p| p.map(f32::to_bits)).collect()
}
