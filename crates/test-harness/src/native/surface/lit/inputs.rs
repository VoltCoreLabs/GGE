//! Owned-camera capability adapter. Resolve and validate real textures/SRVs as a group before
//! submitting *any* readback copy. This is diagnostic code for this one synthetic scene.
use super::{Case, DepthSlot, Gpu, Outputs};
use crate::{
    frame_model::{Key, Metadata, Request, synthetic_rate_hz},
    native::ReadMap,
    scene_model::SIZE,
    surface_model::{Pose, SceneSet, Surface, WATER_Y, expected_for},
};
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{Direct3D::D3D_SRV_DIMENSION_TEXTURE2D, Direct3D11::*, Dxgi::Common::*},
    core::Interface,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::native) enum Channel {
    SceneLinearRec709,
    DeviceDepthLess,
    WorldNormalAndValid,
    UvMotionStatus,
    VisibleWaterMask,
}
const CHANNELS: [Channel; 5] = [
    Channel::SceneLinearRec709,
    Channel::DeviceDepthLess,
    Channel::WorldNormalAndValid,
    Channel::UvMotionStatus,
    Channel::VisibleWaterMask,
];
impl Channel {
    fn formats(self) -> (DXGI_FORMAT, DXGI_FORMAT) {
        match self {
            Self::DeviceDepthLess => (DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_FLOAT),
            Self::VisibleWaterMask => (DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32_UINT),
            Self::SceneLinearRec709 | Self::WorldNormalAndValid | Self::UvMotionStatus => (
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
            ),
        }
    }
}
#[derive(Clone, Copy)]
struct View<'a> {
    kind: Channel,
    texture: &'a ID3D11Texture2D,
    srv: &'a ID3D11ShaderResourceView,
    staging: &'a ID3D11Texture2D,
}
fn owned<'a>(gpu: &'a Gpu, o: &'a Outputs, d: &'a DepthSlot, kind: Channel) -> View<'a> {
    if kind == Channel::DeviceDepthLess {
        return View {
            kind,
            texture: &d.resource,
            srv: &d.srv,
            staging: &o.depth_read,
        };
    }
    let target = match kind {
        Channel::SceneLinearRec709 => &o.hdr,
        Channel::WorldNormalAndValid => &gpu.normal,
        Channel::UvMotionStatus => &gpu.motion,
        Channel::VisibleWaterMask => &o.mask,
        Channel::DeviceDepthLess => unreachable!(),
    };
    View {
        kind,
        texture: &target.gpu,
        srv: &target.sample,
        staging: &target.read,
    }
}
// Absence is typed: a water tag is not full material data, synthetic pre-overlay is not game PreUI,
// and an authored fixture lamp is not an integrated game environment/lighting stage.
#[derive(Default)]
struct Unavailable<'a> {
    color_ldr: Option<&'a ID3D11ShaderResourceView>,
    roughness_metallic: Option<&'a ID3D11ShaderResourceView>,
    game_pre_ui: Option<&'a ID3D11ShaderResourceView>,
    game_lighting: Option<&'a ID3D11ShaderResourceView>,
    transparent_composition: Option<&'a ID3D11ShaderResourceView>,
}
impl Unavailable<'_> {
    fn remains_absent(&self) -> bool {
        self.color_ldr.is_none()
            && self.roughness_metallic.is_none()
            && self.game_pre_ui.is_none()
            && self.game_lighting.is_none()
            && self.transparent_composition.is_none()
    }
}

pub(super) fn request(gpu: &Gpu, pose: Pose) -> Request {
    Request {
        key: Key {
            generation: gpu.generation,
            frame: pose.id,
        },
        extent: SIZE,
    }
}
/// Borrowed shader inputs from the owned producer; future renderers get views only through
/// with_current_views. A raw COM clone is never a substitute for revalidating this frame.
pub(in crate::native) struct FrameInputs<'a> {
    gpu: &'a Gpu,
    slot: &'a DepthSlot,
    o: &'a Outputs,
    meta: Metadata,
    light: Case,
    serial: NonZeroU64,
    views: [View<'a>; 5],
    qualified_motion: Option<&'a ID3D11ShaderResourceView>,
    absent: Unavailable<'a>,
}
/// One inseparable live HDR capability; the consumer cannot supply its own light, serial or texture.
pub(in crate::native) struct QualifiedHdr<'a> {
    pub(in crate::native) meta: &'a Metadata,
    pub(in crate::native) srv: &'a ID3D11ShaderResourceView,
    pub(in crate::native) submission: NonZeroU64,
    pub(in crate::native) lamp: &'static str,
}
pub(in crate::native) struct ValidatedView<'a> {
    pub(in crate::native) kind: Channel,
    pub(in crate::native) srv: &'a ID3D11ShaderResourceView,
}
impl<'a> FrameInputs<'a> {
    pub(super) fn acquire(
        gpu: &'a Gpu,
        slot: &'a DepthSlot,
        pose: Pose,
        light: Case,
        req: Request,
    ) -> Result<Self, String> {
        let meta = Metadata::from_pose(req, pose)?;
        if req.key.generation != gpu.generation {
            return Err("frame generation differs from current producer".into());
        }
        let o = gpu.lit.as_ref().ok_or("wet capabilities unavailable")?;
        let serial = o
            .last
            .borrow()
            .as_ref()
            .filter(|s| s.stamp == req.key && s.light == light && s.depth == slot.resource)
            .map(|s| s.serial)
            .ok_or("no matching submitted frame resources")?;
        if slot.submitted.get() != Some(req.key) {
            return Err("current D32 not submitted for requested frame".into());
        }
        let views = CHANNELS.map(|kind| owned(gpu, o, slot, kind));
        let qualified_motion = meta.previous.map(|_| views[3].srv);
        Ok(Self {
            gpu,
            slot,
            o,
            meta,
            light,
            serial,
            views,
            qualified_motion,
            absent: Unavailable::default(),
        })
    }

    fn gate(&self, req: Request) -> Result<(), String> {
        if req.extent.0 == 0 || req.extent.1 == 0 {
            return Err("frame output is suspended".into());
        }
        if req.key != self.meta.key || req.extent != self.meta.extent {
            return Err("consumer requested different frame, generation or extent".into());
        }
        if !self.o.last.borrow().as_ref().is_some_and(|s| {
            s.serial == self.serial
                && s.stamp == req.key
                && s.light == self.light
                && s.depth == self.slot.resource
        }) || self.slot.submitted.get() != Some(req.key)
        {
            return Err("stale frame submission or depth identity".into());
        }
        if !self.absent.remains_absent()
            || self.qualified_motion.is_some() != self.meta.previous.is_some()
            || self
                .qualified_motion
                .is_some_and(|s| s != self.views[3].srv)
        {
            return Err("unavailable capabilities were mislabeled".into());
        }
        Ok(())
    }
    /// The HDR role is explicitly synthetic pre-overlay scene-linear Rec.709, not an already
    /// display-encoded color. A renderer may borrow this SRV only while the producer ticket matches.
    fn hdr_srv(&self, req: Request) -> Result<&ID3D11ShaderResourceView, String> {
        self.gate(req)?;
        let v = self.views[0];
        let wanted = owned(self.gpu, self.o, self.slot, Channel::SceneLinearRec709);
        if v.kind != wanted.kind || v.texture != wanted.texture || v.srv != wanted.srv {
            return Err("wrong role or owning resource for HDR".into());
        }
        Ok(v.srv)
    }

    fn resolved(
        &self,
        ctx: &ID3D11DeviceContext,
        req: Request,
    ) -> Result<Vec<ValidatedView<'_>>, String> {
        self.gate(req)?;
        let hdr = self.hdr_srv(req)?;
        let dev = self.gpu.immediate_device(ctx)?;
        let mut out = Vec::with_capacity(CHANNELS.len());
        for (i, (v, wanted_kind)) in self.views.iter().zip(CHANNELS).enumerate() {
            let wanted = owned(self.gpu, self.o, self.slot, wanted_kind);
            if v.kind != wanted_kind
                || v.texture != wanted.texture
                || v.srv != wanted.srv
                || v.staging != wanted.staging
            {
                return Err("frame-input binding has wrong role or resource identity".into());
            }
            let srv = if i == 0 { hdr } else { v.srv };
            let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            let mut td = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: live borrowed handles and correctly typed out descriptors. Never read a
            // union member until the driver reports its matching view dimension.
            let (resource, owner) = unsafe {
                srv.GetDesc(&mut sd);
                v.texture.GetDesc(&mut td);
                (
                    srv.GetResource()
                        .map_err(|e| format!("frame SRV resource: {e}"))?,
                    srv.GetDevice()
                        .map_err(|e| format!("frame SRV device: {e}"))?,
                )
            };
            let actual: ID3D11Texture2D = resource
                .cast()
                .map_err(|e| format!("frame resource is not 2D: {e}"))?;
            let (storage, view) = wanted_kind.formats();
            if owner != dev
                || &actual != v.texture
                || sd.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
                || sd.Format != view
                || td.Format != storage
                || (td.Width, td.Height) != req.extent
                || td.ArraySize != 1
                || td.MipLevels != 1
                || td.SampleDesc.Count != 1
                || td.SampleDesc.Quality != 0
                || td.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 == 0
            {
                return Err(format!(
                    "invalid native device/resource/encoding or extent for {wanted_kind:?}"
                ));
            }
            // SAFETY: Texture2D view dimension was just checked.
            let sub = unsafe { sd.Anonymous.Texture2D };
            if sub.MostDetailedMip != 0 || sub.MipLevels != 1 {
                return Err("not an exact base-mip frame SRV".into());
            }
            out.push(ValidatedView {
                kind: wanted_kind,
                srv,
            });
        }
        Ok(out)
    }

    /// All five roles are validated together before the callback receives any borrowed view.
    /// The guard also rejects reentrant redraw on this owned single-threaded scene.
    pub(in crate::native) fn with_current_views<T>(
        &self,
        ctx: &ID3D11DeviceContext,
        req: Request,
        operation: impl FnOnce(
            &Metadata,
            &[ValidatedView<'_>],
            Option<&ID3D11ShaderResourceView>,
        ) -> Result<T, String>,
    ) -> Result<T, String> {
        let _read = self
            .o
            .last
            .try_borrow()
            .map_err(|_| "frame producer is changing")?;
        let verified = self.resolved(ctx, req)?;
        operation(&self.meta, &verified, self.qualified_motion)
    }
    pub(in crate::native) fn with_current_hdr<T>(
        &self,
        ctx: &ID3D11DeviceContext,
        req: Request,
        use_view: impl FnOnce(QualifiedHdr<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_current_views(ctx, req, |meta, views, _| {
            let hdr = views
                .iter()
                .find(|v| v.kind == Channel::SceneLinearRec709)
                .ok_or("no current scene HDR view")?;
            use_view(QualifiedHdr {
                meta,
                srv: hdr.srv,
                submission: self.serial,
                lamp: self.light.name(),
            })
        })
    }
    pub(super) fn stage(&self, ctx: &ID3D11DeviceContext, req: Request) -> Result<(), String> {
        self.with_current_views(ctx, req, |_, views, _| {
            let mut copies = Vec::with_capacity(views.len());
            for v in views {
                // SAFETY: this is the exact current shader-resource view validated for its role.
                // Get every resource successfully before issuing any copy, including for depth.
                let src = unsafe { v.srv.GetResource() }
                    .map_err(|e| format!("staging frame SRV: {e}"))?;
                copies.push((src, owned(self.gpu, self.o, self.slot, v.kind).staging));
            }
            for (src, dst) in copies {
                // SAFETY: full compatible owned subresources, unmapped destinations, unbound outputs.
                unsafe { ctx.CopyResource(dst, &src) }
            }
            Ok(())
        })
    }
    pub(super) fn probe(&self, ctx: &ID3D11DeviceContext, req: Request) -> Result<Report, String> {
        self.gate(req)?;
        self.gpu.immediate_device(ctx)?;
        let (x, y) = (32u32, 42u32);
        let mut sampled = None;
        ReadMap::new(ctx, self.views[1].staging)?.rows_for_format(
            self.meta.extent,
            DXGI_FORMAT_R32_TYPELESS,
            |row, data| {
                if row == y {
                    sampled = data
                        .as_chunks::<4>()
                        .0
                        .get(x as usize)
                        .map(|p| f32::from_le_bytes(*p))
                }
                Ok(())
            },
        )?;
        let world = self
            .meta
            .world_position(x, y, sampled.ok_or("no depth probe")?)
            .ok_or("no world surface at the frame depth probe")?;
        let pose = POSES_FOR_REPORT
            .iter()
            .find(|p| p.id == req.key.frame)
            .ok_or("missing scenario pose")?;
        let surface = expected_for(SceneSet::WithWater, *pose, x, y)
            .ok_or("ambiguous world probe")?
            .surface;
        let residual = match surface {
            Surface::Water => world[1] - WATER_Y,
            Surface::Facet => world[2] - (2. + 0.25 * world[0] + 0.125 * world[1]),
            Surface::Panel => world[2] - 4.,
            Surface::Sky => return Err("sky is not a world-space probe".into()),
        };
        if !residual.is_finite() || residual.abs() > 1.5e-4 {
            return Err(format!(
                "native depth reconstruction misses {surface:?}: {world:?}"
            ));
        }
        Ok(Report {
            key: req.key,
            space: self.meta.space,
            depth: self.meta.depth,
            uv: self.meta.motion,
            serial: self.serial,
            tick: self.meta.clock.tick,
            delta: self.meta.clock.delta_ticks,
            previous: self.meta.previous.map(|(k, _)| k.frame),
            motion: self.qualified_motion.is_some(),
            near: self.meta.near,
            far: self.meta.far,
            world,
        })
    }
}
use crate::surface_model::POSES as POSES_FOR_REPORT;
pub(super) struct Report {
    key: Key,
    space: crate::frame_model::FrameSpace,
    depth: crate::frame_model::DeviceDepth,
    uv: crate::frame_model::MotionConvention,
    serial: NonZeroU64,
    tick: u64,
    delta: Option<u64>,
    previous: Option<u64>,
    motion: bool,
    near: f32,
    far: f32,
    world: [f32; 3],
}
impl Report {
    pub(super) fn print(&self, driver: &str) {
        let color = self.space.encoding();
        let depth = self.depth.encoding();
        let uv = self.uv.encoding();
        let number = |x: Option<u64>| x.map_or_else(|| "none".into(), |v| v.to_string());
        println!(
            "PASS frame-inputs driver={driver} source=owned-synthetic stage=pre-overlay generation={} frame={} submission={} size=64x64 tick={}/{} delta_ticks={} previous_frame={} sampleable=hdr,depth,normals,motion-status,water-mask motion_vectors={} uv={uv} color={color} depth={depth} near={} far={} camera=lh-row-major world_32_42=[{:.6},{:.6},{:.6}] game_pre_ui=unavailable general_materials=unavailable transparent=unavailable",
            self.key.generation,
            self.key.frame,
            self.serial,
            self.tick,
            synthetic_rate_hz(),
            number(self.delta),
            number(self.previous),
            if self.motion {
                "per-pixel-validity"
            } else {
                "unavailable"
            },
            self.near,
            self.far,
            self.world[0],
            self.world[1],
            self.world[2]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Options,
        native::{create_device, descriptor, scene::Reset, texture},
        surface_model::POSES,
    };
    #[test]
    fn native_frame_rejects_same_device_deferred_before_callback_or_staging() {
        let (device, ctx, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let mut deferred = None;
        // SAFETY: this test owns both contexts; never execute nor submit a deferred command list.
        unsafe {
            device
                .CreateDeferredContext(0, Some(&mut deferred))
                .unwrap()
        };
        let deferred = deferred.unwrap();
        assert_eq!(unsafe { deferred.GetType() }, D3D11_DEVICE_CONTEXT_DEFERRED);
        let gpu = Gpu::for_scene(&device, NonZeroU64::MIN, SceneSet::WithWater).unwrap();
        let slot = DepthSlot::new(&device).unwrap();
        let _reset = Reset(&ctx);
        gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
            .unwrap();
        let req = request(&gpu, POSES[0]);
        let frame = FrameInputs::acquire(&gpu, &slot, POSES[0], Case::Key, req).unwrap();
        let called = std::cell::Cell::new(false);
        let admission = frame.with_current_views(&deferred, req, |_, _, _| {
            called.set(true);
            Ok(())
        });
        assert!(
            matches!(admission,Err(ref reason) if reason.contains("owned immediate"))
                && !called.get(),
            "same-device deferred admission={admission:?}, callback_called={}",
            called.get()
        );
        assert!(
            frame
                .stage(&deferred, req)
                .unwrap_err()
                .contains("owned immediate")
        );
        assert!(matches!(frame.probe(&deferred,req),Err(e) if e.contains("owned immediate")));
        assert!(
            gpu.draw_inner(&deferred, 0, &slot, None, Some(Case::Key))
                .unwrap_err()
                .contains("owned immediate")
        );
        frame.stage(&ctx, req).unwrap();
        frame.probe(&ctx, req).unwrap();
    }
    #[test]
    fn native_packet_rejects_stale_same_frame_foreign_roles_device_and_resize() {
        let (device, ctx, _) = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap();
        let other_ctx = create_device(&Options {
            warp: true,
            ..Default::default()
        })
        .unwrap()
        .1;
        let gpu = Gpu::for_scene(&device, NonZeroU64::MIN, SceneSet::WithWater).unwrap();
        let slot = DepthSlot::new(&device).unwrap();
        let _reset = Reset(&ctx);
        let draw = |case| gpu.draw_inner(&ctx, 0, &slot, None, Some(case)).unwrap();
        let req = request(&gpu, POSES[0]);
        let acquire = || FrameInputs::acquire(&gpu, &slot, POSES[0], Case::Key, req).unwrap();
        draw(Case::Key);
        let first = acquire();
        first.stage(&ctx, req).unwrap();
        assert!(first.qualified_motion.is_none() && first.meta.previous.is_none());
        let next_gen = Request {
            key: Key {
                generation: NonZeroU64::new(2).unwrap(),
                ..req.key
            },
            ..req
        };
        assert!(
            first
                .stage(&ctx, next_gen)
                .unwrap_err()
                .contains("different")
        );
        assert!(
            first
                .stage(
                    &ctx,
                    Request {
                        extent: (0, 0),
                        ..req
                    }
                )
                .unwrap_err()
                .contains("suspended")
        );
        // Actual replacement output with a different extent. Never pretend that resizing its
        // destination magically regenerated the old 64x64 scene inputs.
        let resized = texture(&device, &descriptor(80, 48)).unwrap();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { resized.GetDesc(&mut desc) };
        let out = Request {
            extent: (desc.Width, desc.Height),
            ..req
        };
        assert!(first.stage(&ctx, out).unwrap_err().contains("different"));
        assert!(
            matches!(FrameInputs::acquire(&gpu,&slot,POSES[0],Case::Key,out),Err(e) if e.contains("extent"))
        );
        assert!(
            first
                .stage(&other_ctx, req)
                .unwrap_err()
                .contains("native device")
        );
        let mut bad = acquire();
        bad.views.swap(0, 2); // same RGBA32F shape, completely different meaning
        assert!(bad.stage(&ctx, req).unwrap_err().contains("wrong role"));
        let mut bad = acquire();
        bad.views[4].srv = bad.views[2].srv;
        assert!(bad.stage(&ctx, req).unwrap_err().contains("identity"));
        draw(Case::Raking);
        draw(Case::Key);
        assert!(first.stage(&ctx, req).unwrap_err().contains("stale"));
        let fresh = acquire();
        fresh
            .with_current_views(&ctx, req, |meta, bindings, motion| {
                assert_eq!(meta.key, req.key);
                assert_eq!(bindings.len(), 5);
                assert!(motion.is_none());
                assert!(
                    gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
                        .unwrap_err()
                        .contains("frame consumer")
                );
                Ok(())
            })
            .unwrap();
        assert_ne!(fresh.serial, first.serial);
        fresh.stage(&ctx, req).unwrap();
        gpu.lit.as_ref().unwrap().sequence.set(u64::MAX);
        assert!(
            gpu.draw_inner(&ctx, 0, &slot, None, Some(Case::Key))
                .unwrap_err()
                .contains("exhausted")
        );
        assert!(fresh.stage(&ctx, req).is_err());
    }
}
