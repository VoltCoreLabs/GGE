//! Private serialized native context; exact owned source loan, explicit material chart and native view binding.
use super::{
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer::{Loan, Slot},
    scene,
};
use gge_shader_pack::{
    SsrOwnedPack,
    ssr::{self, Action, Frame, Inputs, Pass, Proven, Role, Work},
};
use windows::{Win32::Graphics::Direct3D11::*, core::IUnknown};
pub(super) fn material_chart(f: Frame) -> Image {
    scene::pixels(f.geometry)
        .iter()
        .map(|p| match p.kind {
            scene::Kind::Floor => [0.125, 0.65, 1., 0.],
            scene::Kind::Sky => [0.; 4],
            _ => [0.75, 0., 1., 0.],
        })
        .collect()
}
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    trace: ID3D11ComputeShader,
    temporal: ID3D11ComputeShader,
    composite: ID3D11ComputeShader,
    trace_cb: ID3D11Buffer,
    resolve_cb: ID3D11Buffer,
    materials: [Tex; 2],
    fresh: Tex,
    hit: [Tex; 2],
    resolved: [Tex; 2],
    diagnostic: Tex,
    output: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, p: &SsrOwnedPack) -> R<Self> {
        let e = f.geometry.extent;
        let layer = || Tex::new(g, e, Kind::Compute, None);
        Ok(Self {
            extent: e,
            generation: f.geometry.stamp.generation,
            trace: g.cs(&p.trace)?,
            temporal: g.cs(&p.temporal)?,
            composite: g.cs(&p.composite)?,
            trace_cb: g.buffer(ssr::TRACE_BYTES as u32, D3D11_BIND_CONSTANT_BUFFER, None)?,
            resolve_cb: g.buffer(ssr::RESOLVE_BYTES as u32, D3D11_BIND_CONSTANT_BUFFER, None)?,
            materials: [
                Tex::new(g, e, Kind::Input, None)?,
                Tex::new(g, e, Kind::Input, None)?,
            ],
            fresh: layer()?,
            hit: [layer()?, layer()?],
            resolved: [layer()?, layer()?],
            diagnostic: Tex::new(g, e, Kind::Output, None)?,
            output: Tex::new(g, e, Kind::Output, None)?,
        })
    }
}
struct Committed {
    frame: Frame,
    slot: usize,
    depth: IUnknown,
    normal: IUnknown,
    material: IUnknown,
}
impl Committed {
    fn matches(&self, f: ao_frame::Geometry, previous: &Slot, mat: &Tex) -> R<bool> {
        Ok(self.frame.geometry == f
            && self.depth == id(&previous.depth.tex)?
            && self.normal == id(&previous.normal.tex)?
            && self.material == id(&mat.tex)?)
    }
}
mod ao_frame {
    pub(super) type Geometry = gge_shader_pack::ao::Frame;
}
pub(super) struct Receipt {
    pub texture: ID3D11Texture2D,
    pub work: Option<Work>,
    slot: usize,
}
#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub material: Image,
    pub fresh: Image,
    pub hit: Image,
    pub resolved: Image,
    pub diagnostic: Image,
    pub composite: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a SsrOwnedPack,
    resources: Option<Resources>,
    committed: Option<Committed>,
    last_attempt: Option<Frame>,
    last_slot: usize,
    dispatches: u64,
}
fn dispatch<const N: usize, const M: usize>(
    g: &Gpu,
    shader: &ID3D11ComputeShader,
    cb: Option<&ID3D11Buffer>,
    reads: [Option<ID3D11ShaderResourceView>; N],
    writes: [Option<ID3D11UnorderedAccessView>; M],
    e: [u32; 2],
) {
    let clear_r: [Option<ID3D11ShaderResourceView>; N] = std::array::from_fn(|_| None);
    let clear_w: [Option<ID3D11UnorderedAccessView>; M] = std::array::from_fn(|_| None);
    // SAFETY: private serialized context, exact verified roles and resource identity; clear every touched binding.
    unsafe {
        g.ctx.CSSetShader(shader, None);
        g.ctx.CSSetConstantBuffers(0, Some(&[cb.cloned()]));
        g.ctx.CSSetShaderResources(0, Some(&reads));
        g.ctx
            .CSSetUnorderedAccessViews(0, M as u32, Some(writes.as_ptr()), None);
        g.ctx.Dispatch(e[0].div_ceil(8), e[1].div_ceil(8), 1);
        g.ctx
            .CSSetUnorderedAccessViews(0, M as u32, Some(clear_w.as_ptr()), None);
        g.ctx.CSSetShaderResources(0, Some(&clear_r));
        g.ctx.CSSetConstantBuffers(0, Some(&[None]));
        g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: &'a SsrOwnedPack) -> Self {
        Self {
            g,
            pack,
            resources: None,
            committed: None,
            last_attempt: None,
            last_slot: 0,
            dispatches: 0,
        }
    }
    pub fn count(&self) -> u64 {
        self.dispatches
    }
    pub fn allocated(&self) -> bool {
        self.resources.is_some()
    }
    pub fn render(
        &mut self,
        enabled: bool,
        f: Frame,
        source: &Loan<'_>,
        motion_enabled: bool,
    ) -> R<Receipt> {
        if f.geometry != source.frame() {
            return Err("retagged SSR geometry loan".into());
        }
        let geo = f.geometry;
        let e = geo.extent;
        if self.last_attempt.is_some_and(|p| {
            let p = p.geometry;
            geo.stamp.submission <= p.stamp.submission
                || geo.stamp.generation < p.stamp.generation
                || geo.stamp.generation == p.stamp.generation
                    && (geo.stamp.frame < p.stamp.frame
                        || geo.clock_ns < p.clock_ns
                        || geo.stamp.frame == p.stamp.frame && geo.clock_ns != p.clock_ns)
        }) {
            return Err("stale SSR request before any mutation".into());
        }
        self.last_attempt = Some(f);
        let previous = self.committed.take();
        let s = source.current();
        let bypass = || Receipt {
            texture: s.original.tex.clone(),
            work: None,
            slot: self.last_slot,
        };
        if !enabled {
            return Ok(bypass());
        }
        f.validate()
            .map_err(|why| format!("SSR settings {why:?}"))?;
        if f.settings.strength == 0. {
            return Ok(bypass());
        }
        let g = self.g;
        // The known synthetic material provider is explicit; never infer roughness from color.
        // Old material belongs only to the same previous native geometry and same SSR slot.
        let matching_native = match (
            previous.as_ref(),
            source.previous(),
            self.resources.as_ref(),
        ) {
            (Some(p), Some((old, slot)), Some(r)) => p.matches(old, slot, &r.materials[p.slot])?,
            _ => false,
        };
        let reallocate = self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != e || r.generation != geo.stamp.generation);
        if reallocate {
            self.resources = Some(Resources::new(g, f, self.pack)?);
        }
        let r = self.resources.as_ref().ok_or("no SSR resources")?;
        let slot = 1 - self.last_slot;
        let v = |t: &Tex| t.evidence(g);
        let proof = |t: &Tex, role: Role| {
            v(t).map(|view| Proven {
                stamp: geo.stamp,
                role,
                view,
            })
        };
        let inputs = Inputs {
            depth: proof(&s.depth, Role::Depth)?,
            normal: proof(&s.normal, Role::WorldNormal)?,
            material: proof(&r.materials[slot], Role::Material)?,
            base: proof(&s.original, Role::LinearBase)?,
            motion: if matching_native && motion_enabled && !reallocate {
                Some(proof(&s.motion, Role::Motion)?)
            } else {
                None
            },
        };
        let Action::Trace(work) =
            ssr::select(true, f, Some(inputs), previous.as_ref().map(|p| p.frame))
                .map_err(|why| format!("SSR admission {why:?}"))?
        else {
            return Ok(bypass());
        };
        let m = &r.materials[slot];
        let check = |p, views: &[gge_shader_pack::ao::View]| {
            ssr::validate_views(e, p, views).map_err(|x| format!("SSR exact binding roles {x:?}"))
        };
        check(
            Pass::Trace,
            &[
                v(&s.depth)?,
                v(&s.normal)?,
                v(m)?,
                v(&s.original)?,
                v(&r.fresh)?,
                v(&r.hit[slot])?,
            ],
        )?;
        let (motion, old_reflection, old_hit, old_depth, old_normal, old_material) =
            if work.prior().is_some() {
                let (prior, old) = source.previous().ok_or("missing exact SSR predecessor")?;
                let old_index = previous.as_ref().ok_or("no SSR committed")?.slot;
                if old_index == slot || Some(prior) != work.prior().map(|p| p.geometry) {
                    return Err("SSR predecessor slot/congruence".into());
                }
                check(
                    Pass::HistoryResolve,
                    &[
                        v(&r.fresh)?,
                        v(&r.hit[slot])?,
                        v(&s.depth)?,
                        v(&s.normal)?,
                        v(m)?,
                        v(&s.motion)?,
                        v(&r.resolved[old_index])?,
                        v(&r.hit[old_index])?,
                        v(&old.depth)?,
                        v(&old.normal)?,
                        v(&r.materials[old_index])?,
                        v(&r.resolved[slot])?,
                        v(&r.diagnostic)?,
                    ],
                )?;
                (
                    s.motion.read_view()?,
                    r.resolved[old_index].read_view()?,
                    r.hit[old_index].read_view()?,
                    old.depth.read_view()?,
                    old.normal.read_view()?,
                    r.materials[old_index].read_view()?,
                )
            } else {
                check(
                    Pass::FreshResolve,
                    &[
                        v(&r.fresh)?,
                        v(&r.hit[slot])?,
                        v(&s.depth)?,
                        v(&s.normal)?,
                        v(m)?,
                        v(&r.resolved[slot])?,
                        v(&r.diagnostic)?,
                    ],
                )?;
                (None, None, None, None, None, None)
            };
        check(
            Pass::Composite,
            &[v(&s.original)?, v(m)?, v(&r.resolved[slot])?, v(&r.output)?],
        )?;
        let committed = Committed {
            frame: f,
            slot,
            depth: id(&s.depth.tex)?,
            normal: id(&s.normal.tex)?,
            material: id(&m.tex)?,
        };
        let tr = f.trace_constants().map_err(|x| format!("{x:?}"))?;
        let re = work.resolve_constants();
        let a = [
            s.depth.read_view()?,
            s.normal.read_view()?,
            m.read_view()?,
            s.original.read_view()?,
        ];
        let aw = [r.fresh.write_view()?, r.hit[slot].write_view()?];
        let b = [
            r.fresh.read_view()?,
            r.hit[slot].read_view()?,
            s.depth.read_view()?,
            s.normal.read_view()?,
            m.read_view()?,
            motion,
            old_reflection,
            old_hit,
            old_depth,
            old_normal,
            old_material,
        ];
        let bw = [r.resolved[slot].write_view()?, r.diagnostic.write_view()?];
        let c = [
            s.original.read_view()?,
            m.read_view()?,
            r.resolved[slot].read_view()?,
        ];
        let cw = [r.output.write_view()?];
        m.upload(g, &material_chart(f))?;
        // SAFETY: exact checked byte lengths of owned constant buffers.
        unsafe {
            g.ctx
                .UpdateSubresource(&r.trace_cb, 0, None, tr.as_ptr().cast(), 0, 0);
            g.ctx
                .UpdateSubresource(&r.resolve_cb, 0, None, re.as_ptr().cast(), 0, 0);
        }
        dispatch(g, &r.trace, Some(&r.trace_cb), a, aw, e);
        dispatch(g, &r.temporal, Some(&r.resolve_cb), b, bw, e);
        dispatch(g, &r.composite, None, c, cw, e);
        g.device_ok()?;
        self.dispatches = self
            .dispatches
            .checked_add(3)
            .ok_or("SSR dispatch overflow")?;
        self.last_slot = slot;
        self.committed = Some(committed);
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(work),
            slot,
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let w = receipt.work.ok_or("no SSR observation on bypass")?;
        let r = self.resources.as_ref().ok_or("SSR scratch unavailable")?;
        if self
            .committed
            .as_ref()
            .is_none_or(|p| p.frame != w.current() || p.slot != receipt.slot)
            || id(&receipt.texture)? != id(&r.output.tex)?
        {
            return Err("old SSR receipt cannot label overwritten scratch".into());
        }
        let i = receipt.slot;
        Ok(Observed {
            material: self.g.floats(&r.materials[i])?,
            fresh: self.g.floats(&r.fresh)?,
            hit: self.g.floats(&r.hit[i])?,
            resolved: self.g.floats(&r.resolved[i])?,
            diagnostic: self.g.floats(&r.diagnostic)?,
            composite: self.g.floats(&r.output)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self.resources.as_ref().ok_or("no SSR retained output")?;
        unsafe {
            self.g.ctx.ClearUnorderedAccessViewFloat(
                r.output.uav.as_ref().ok_or("SSR output")?,
                &[17., 18., 19., 0.25],
            );
        }
        Ok(())
    }
    pub fn sentinel_retained(&self) -> R<bool> {
        Ok(self
            .g
            .floats(
                &self
                    .resources
                    .as_ref()
                    .ok_or("no SSR retained output")?
                    .output,
            )?
            .iter()
            .all(|&x| x == [17., 18., 19., 0.25]))
    }
    /// Independent genuine native hostile inputs; not a successful owned Lab receipt.
    pub fn defence(&self, mut f: Frame) -> R<()> {
        let g = self.g;
        f.geometry.extent = [8, 3];
        let e = f.geometry.extent;
        f.geometry.projection = gge_shader_pack::ao::Projection {
            near: 1.,
            far: 4.,
            tan_half_fov: [1., 1.],
        };
        f.geometry.origin = [0.; 3];
        let r = Resources::new(g, f, self.pack)?;
        let rgba = || Tex::new(g, e, Kind::Input, None);
        let depth_bytes: Vec<_> = (0..24).flat_map(|_| 0.75f32.to_le_bytes()).collect();
        let depth = Tex::new(g, e, Kind::Depth, Some(&depth_bytes))?;
        let missing: Vec<_> = (0..24).flat_map(|_| 1f32.to_le_bytes()).collect();
        let missing_depth = Tex::new(g, e, Kind::Depth, Some(&missing))?;
        let n = rgba()?;
        let old_n = rgba()?;
        let motion = rgba()?;
        let old_hit = rgba()?;
        let old_color = rgba()?;
        let original = rgba()?;
        let normal = [0., 0., -1., 1.];
        let mat = [0.125, 0.65, 1., 0.];
        n.upload(g, &[normal; 24])?;
        r.materials[0].upload(g, &[mat; 24])?;
        original.upload(g, &[[1., 0.5, 0.25, 0.75]; 24])?;
        let c = [0.5, 0.25, 0.125, 0.5];
        let mut fresh = [c; 24];
        fresh[10][0] = 0.75;
        let z = gge_shader_pack::ao::reconstruct(f.geometry.projection, e, [4, 1], 0.75)
            .map_err(|why| format!("{why:?}"))?
            .ok_or("SSR direct position")?[2] as f32;
        let h = [4., 1., z, 1.];
        r.fresh.upload(g, &fresh)?;
        r.hit[0].upload(g, &[h; 24])?;
        let valid_motion = [0., 0., 1., 4.];
        let old = [0.625, 0.25, 0.125, 0.75];
        let mut wire = [0u8; ssr::RESOLVE_BYTES];
        for (i, v) in [
            1f32.to_bits(),
            4f32.to_bits(),
            1f32.to_bits(),
            1f32.to_bits(),
            0,
            0,
            0,
            ssr::HISTORY_WEIGHT.to_bits(),
            0,
            0,
            0,
            0,
            8,
            3,
            1,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            wire[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        let run = |wire: &[u8; ssr::RESOLVE_BYTES],
                   old_depth: &Tex,
                   pn: [f32; 4],
                   pm: [f32; 4],
                   previous_hit: [f32; 4],
                   previous_color: [f32; 4],
                   mv: &[[f32; 4]; 24]|
         -> R<([f32; 4], [f32; 4])> {
            old_n.upload(g, &[pn; 24])?;
            r.materials[1].upload(g, &[pm; 24])?;
            old_hit.upload(g, &[previous_hit; 24])?;
            old_color.upload(g, &[previous_color; 24])?;
            motion.upload(g, mv)?;
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.resolve_cb, 0, None, wire.as_ptr().cast(), 0, 0);
            }
            dispatch(
                g,
                &r.temporal,
                Some(&r.resolve_cb),
                [
                    r.fresh.read_view()?,
                    r.hit[0].read_view()?,
                    depth.read_view()?,
                    n.read_view()?,
                    r.materials[0].read_view()?,
                    motion.read_view()?,
                    old_color.read_view()?,
                    old_hit.read_view()?,
                    old_depth.read_view()?,
                    old_n.read_view()?,
                    r.materials[1].read_view()?,
                ],
                [r.resolved[0].write_view()?, r.diagnostic.write_view()?],
                e,
            );
            Ok((g.floats(&r.resolved[0])?[11], g.floats(&r.diagnostic)?[11]))
        };
        let good = [valid_motion; 24];
        let accepted = (
            [0.578125, 0.25, 0.125, 0.5],
            [ssr::HISTORY_WEIGHT, 3., 1., 4.],
        );
        if run(&wire, &depth, normal, mat, h, old, &good)? != accepted {
            return Err("SSR native history did not use real bounded prior contribution".into());
        }
        // A coplanar neighbor with different actual reflected material (and the
        // same stored z/normal) cannot widen the center's RGB history clamp.
        let mut hits = [h; 24];
        hits[10] = [5., 1., z, 1.];
        let mut materials = [mat; 24];
        materials[13] = [0.5, 0.65, 1., 0.];
        r.hit[0].upload(g, &hits)?;
        r.materials[0].upload(g, &materials)?;
        let clamped = (c, [ssr::HISTORY_WEIGHT, 3., 1., 4.]);
        if run(&wire, &depth, normal, mat, h, old, &good)? != clamped {
            return Err("different actual reflected-hit material widened SSR clamp".into());
        }
        materials[13] = [0.; 4];
        r.materials[0].upload(g, &materials)?;
        if run(&wire, &depth, normal, mat, h, old, &good)? != clamped {
            return Err("invalid actual reflected-hit material widened SSR clamp".into());
        }
        r.materials[0].upload(g, &[mat; 24])?;
        hits[10] = [2., 1., z, 1.];
        r.hit[0].upload(g, &hits)?;
        if run(&wire, &depth, normal, mat, h, old, &good)? != clamped {
            return Err("malformed neighbor self-hit widened SSR clamp".into());
        }
        hits[11] = [3., 1., z, 1.];
        r.hit[0].upload(g, &hits)?;
        if run(&wire, &depth, normal, mat, h, old, &good)? != ([0.; 4], [0., -1., -1., 0.]) {
            return Err("malformed current self-hit admitted previous SSR".into());
        }
        let mut no_history = wire;
        no_history[56..60].copy_from_slice(&0u32.to_le_bytes());
        if run(&no_history, &depth, normal, mat, h, old, &good)? != ([0.; 4], [0., -1., -1., 0.]) {
            return Err("malformed current self-hit survived fresh SSR".into());
        }
        r.hit[0].upload(g, &[h; 24])?;
        let mut bad_receiver = good;
        bad_receiver[11] = [0., 0., 0., 3.];
        let mut bad_hit = good;
        bad_hit[12] = [0., 0., 0., 3.];
        for (d, pn, pm, ph, a, m, reason) in [
            (&depth, normal, mat, h, old, &bad_receiver, 1.),
            (&depth, normal, mat, h, old, &bad_hit, 2.),
            (&missing_depth, normal, mat, h, old, &good, 1.),
            (&depth, [0., 1., 0., 1.], mat, h, old, &good, 1.),
            (&depth, normal, [0.5, 0.65, 1., 0.], h, old, &good, 1.),
            (&depth, normal, mat, [5., 1., z, 1.], old, &good, 3.),
            (&depth, normal, mat, [4., 1., 1., 1.], old, &good, 3.),
            (&depth, normal, mat, h, [1., 0.25, 0.125, 0.75], &good, 3.),
            (
                &depth,
                normal,
                mat,
                h,
                [f32::NAN, 0.25, 0.125, 0.75],
                &good,
                3.,
            ),
        ] {
            if run(&wire, d, pn, pm, ph, a, m)? != (c, [0., -1., -1., reason]) {
                return Err(format!("SSR native rejected prior reason {reason} not fresh").into());
            }
        }
        for (i, v) in [
            (0, f32::NAN.to_bits()),
            (7, 1f32.to_bits()),
            (10, f32::NAN.to_bits()),
            (11, 1f32.to_bits()),
            (14, 2),
            (15, 1),
        ] {
            let mut bad = wire;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            if run(&bad, &depth, normal, mat, h, old, &good)? != (c, [0., -1., -1., 0.]) {
                return Err("invalid SSR history wire reused prior".into());
            }
        }
        let mut miss = fresh;
        miss[11] = [0.; 4];
        r.fresh.upload(g, &miss)?;
        if run(&wire, &depth, normal, mat, h, old, &good)? != ([0.; 4], [0., -1., -1., 0.]) {
            return Err("SSR old reflection resurrected current miss".into());
        }
        let mut bad = wire;
        bad[48..52].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx.ClearUnorderedAccessViewFloat(
                r.resolved[0].uav.as_ref().unwrap(),
                &[7., 8., 9., 10.],
            );
            g.ctx.ClearUnorderedAccessViewFloat(
                r.diagnostic.uav.as_ref().unwrap(),
                &[11., 12., 13., 14.],
            );
        }
        if run(&bad, &depth, normal, mat, h, old, &good)?
            != ([7., 8., 9., 10.], [11., 12., 13., 14.])
        {
            return Err("SSR wrong extent wrote native sentinel".into());
        }
        // Direct malformed trace wire writes no valid reflection; planar wall cannot
        // produce invented behind-camera/offscreen radiance.
        let mut trace = f.trace_constants().map_err(|why| format!("{why:?}"))?;
        let do_trace = |wire: &[u8; ssr::TRACE_BYTES]| -> R<()> {
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.trace_cb, 0, None, wire.as_ptr().cast(), 0, 0);
            }
            dispatch(
                g,
                &r.trace,
                Some(&r.trace_cb),
                [
                    depth.read_view()?,
                    n.read_view()?,
                    r.materials[0].read_view()?,
                    original.read_view()?,
                ],
                [r.fresh.write_view()?, r.hit[0].write_view()?],
                e,
            );
            Ok(())
        };
        do_trace(&trace)?;
        if g.floats(&r.fresh)?.iter().any(|&a| a != [0.; 4])
            || g.floats(&r.hit[0])?.iter().any(|&a| a != [0.; 4])
        {
            return Err("SSR invented reflection from single planar wall".into());
        }
        for (i, v) in [
            (0, f32::NAN.to_bits()),
            (4, 0f32.to_bits()),
            (5, 1f32.to_bits()),
            (7, 1f32.to_bits()),
            (10, 17),
            (11, 6),
        ] {
            let mut bad = trace;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            unsafe {
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.fresh.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
            }
            do_trace(&bad)?;
            if g.floats(&r.fresh)?.iter().any(|&a| a != [0.; 4]) {
                return Err("malformed SSR trace admitted data".into());
            }
        }
        trace[32..36].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx
                .ClearUnorderedAccessViewFloat(r.fresh.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
        }
        do_trace(&trace)?;
        if g.floats(&r.fresh)?.iter().any(|&a| a != [7., 8., 9., 10.]) {
            return Err("wrong SSR trace extent overwrote sentinel".into());
        }
        let spoof = Tex {
            tex: r.fresh.tex.clone(),
            srv: r.hit[0].srv.clone(),
            uav: r.fresh.uav.clone(),
            rtv: None,
            dsv: None,
        };
        if spoof.evidence(g).is_ok() {
            return Err("SSR admitted foreign native SRV".into());
        }
        Ok(())
    }
}
