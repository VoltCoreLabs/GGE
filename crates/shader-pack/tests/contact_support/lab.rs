//! Private serialized native geometry and explicit receiver/caster/direct-light source.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer::{Loan, Slot},
};
use gge_shader_pack::{
    ContactOwnedPack,
    contact::{self, Action, Frame, Inputs, Pass, Proven, Role, Work},
};
use windows::{Win32::Graphics::Direct3D11::*, core::IUnknown};
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    trace: ID3D11ComputeShader,
    temporal: ID3D11ComputeShader,
    composite: ID3D11ComputeShader,
    trace_cb: ID3D11Buffer,
    resolve_cb: ID3D11Buffer,
    masks: [Tex; 2],
    direct: [Tex; 2],
    fresh: Tex,
    hit: [Tex; 2],
    trace_diagnostic: Tex,
    resolved: [Tex; 2],
    diagnostic: Tex,
    output: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, p: &ContactOwnedPack) -> R<Self> {
        let e = f.geometry.extent;
        let layer = || Tex::new(g, e, Kind::Compute, None);
        let input = || Tex::new(g, e, Kind::Input, None);
        let output = || Tex::new(g, e, Kind::Output, None);
        Ok(Self {
            extent: e,
            generation: f.geometry.stamp.generation,
            trace: g.cs(&p.trace)?,
            temporal: g.cs(&p.temporal)?,
            composite: g.cs(&p.composite)?,
            trace_cb: g.buffer(
                contact::TRACE_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            resolve_cb: g.buffer(
                contact::RESOLVE_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            masks: [input()?, input()?],
            direct: [input()?, input()?],
            fresh: layer()?,
            hit: [layer()?, layer()?],
            trace_diagnostic: output()?,
            resolved: [layer()?, layer()?],
            diagnostic: output()?,
            output: output()?,
        })
    }
}
struct Committed {
    frame: Frame,
    slot: usize,
    depth: IUnknown,
    normal: IUnknown,
    mask: IUnknown,
    direct: IUnknown,
}
impl Committed {
    fn matches(&self, f: gge_shader_pack::ao::Frame, previous: &Slot, r: &Resources) -> R<bool> {
        Ok(self.frame.geometry == f
            && self.depth == id(&previous.depth.tex)?
            && self.normal == id(&previous.normal.tex)?
            && self.mask == id(&r.masks[self.slot].tex)?
            && self.direct == id(&r.direct[self.slot].tex)?)
    }
}
pub(super) struct Receipt {
    pub texture: ID3D11Texture2D,
    pub work: Option<Work>,
    slot: usize,
}
#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub masks: Image,
    pub direct: Image,
    pub fresh: Image,
    pub hit: Image,
    pub trace_diagnostic: Image,
    pub resolved: Image,
    pub diagnostic: Image,
    pub composite: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a ContactOwnedPack,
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
    pub fn new(g: &'a Gpu, pack: &'a ContactOwnedPack) -> Self {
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
            return Err("retagged contact geometry loan".into());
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
            return Err("stale contact request before any mutation".into());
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
            .map_err(|why| format!("contact settings {why:?}"))?;
        if !f.settings.enabled() {
            return Ok(bypass());
        }
        let g = self.g;
        let matching_native = match (
            previous.as_ref(),
            source.previous(),
            self.resources.as_ref(),
        ) {
            (Some(p), Some((old, slot)), Some(r)) => p.matches(old, slot, r)?,
            _ => false,
        };
        let reallocate = self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != e || r.generation != geo.stamp.generation);
        if reallocate {
            self.resources = Some(Resources::new(g, f, self.pack)?);
        }
        let r = self.resources.as_ref().ok_or("no contact resources")?;
        let slot = 1 - self.last_slot;
        let v = |t: &Tex| t.evidence(g);
        let proof = |t: &Tex, role: Role| {
            v(t).map(|view| Proven {
                stamp: geo.stamp,
                role,
                view,
            })
        };
        let (mask, direct) = (&r.masks[slot], &r.direct[slot]);
        let inputs = Inputs {
            depth: proof(&s.depth, Role::Depth)?,
            normal: proof(&s.normal, Role::WorldNormal)?,
            mask: proof(mask, Role::ReceiverCasterMask)?,
            direct: proof(direct, Role::DirectLight)?,
            base: proof(&s.original, Role::LinearBase)?,
            motion: if matching_native && motion_enabled && !reallocate {
                Some(proof(&s.motion, Role::Motion)?)
            } else {
                None
            },
        };
        let Action::Trace(work) =
            contact::select(true, f, Some(inputs), previous.as_ref().map(|p| p.frame))
                .map_err(|why| format!("contact admission {why:?}"))?
        else {
            return Ok(bypass());
        };
        let check = |p, views: &[gge_shader_pack::ao::View]| {
            contact::validate_views(e, p, views)
                .map_err(|x| format!("contact exact binding roles {x:?}"))
        };
        check(
            Pass::Trace,
            &[
                v(&s.depth)?,
                v(&s.normal)?,
                v(mask)?,
                v(direct)?,
                v(&s.original)?,
                v(&r.fresh)?,
                v(&r.hit[slot])?,
                v(&r.trace_diagnostic)?,
            ],
        )?;
        let (motion, old_shadow, old_hit, old_depth, old_normal, old_mask) =
            if work.prior().is_some() {
                let (prior, old) = source
                    .previous()
                    .ok_or("missing exact contact predecessor")?;
                let old_index = previous.as_ref().ok_or("no contact committed")?.slot;
                if old_index == slot || Some(prior) != work.prior().map(|p| p.geometry) {
                    return Err("contact predecessor slot/congruence".into());
                }
                check(
                    Pass::HistoryResolve,
                    &[
                        v(&r.fresh)?,
                        v(&r.hit[slot])?,
                        v(&s.depth)?,
                        v(&s.normal)?,
                        v(mask)?,
                        v(&s.motion)?,
                        v(&r.resolved[old_index])?,
                        v(&r.hit[old_index])?,
                        v(&old.depth)?,
                        v(&old.normal)?,
                        v(&r.masks[old_index])?,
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
                    r.masks[old_index].read_view()?,
                )
            } else {
                check(
                    Pass::FreshResolve,
                    &[
                        v(&r.fresh)?,
                        v(&r.hit[slot])?,
                        v(&s.depth)?,
                        v(&s.normal)?,
                        v(mask)?,
                        v(&r.resolved[slot])?,
                        v(&r.diagnostic)?,
                    ],
                )?;
                (None, None, None, None, None, None)
            };
        check(
            Pass::Composite,
            &[
                v(&s.original)?,
                v(direct)?,
                v(mask)?,
                v(&r.resolved[slot])?,
                v(&r.output)?,
            ],
        )?;
        let committed = Committed {
            frame: f,
            slot,
            depth: id(&s.depth.tex)?,
            normal: id(&s.normal.tex)?,
            mask: id(&mask.tex)?,
            direct: id(&direct.tex)?,
        };
        let tr = f.trace_constants().map_err(|x| format!("{x:?}"))?;
        let re = work.resolve_constants();
        let a = [
            s.depth.read_view()?,
            s.normal.read_view()?,
            mask.read_view()?,
            direct.read_view()?,
            s.original.read_view()?,
        ];
        let aw = [
            r.fresh.write_view()?,
            r.hit[slot].write_view()?,
            r.trace_diagnostic.write_view()?,
        ];
        let b = [
            r.fresh.read_view()?,
            r.hit[slot].read_view()?,
            s.depth.read_view()?,
            s.normal.read_view()?,
            mask.read_view()?,
            motion,
            old_shadow,
            old_hit,
            old_depth,
            old_normal,
            old_mask,
        ];
        let bw = [r.resolved[slot].write_view()?, r.diagnostic.write_view()?];
        let c = [
            s.original.read_view()?,
            direct.read_view()?,
            mask.read_view()?,
            r.resolved[slot].read_view()?,
        ];
        let cw = [r.output.write_view()?];
        let (m, d) = chart::chart(f);
        mask.upload(g, &m)?;
        direct.upload(g, &d)?;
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
            .ok_or("contact dispatch overflow")?;
        self.last_slot = slot;
        self.committed = Some(committed);
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(work),
            slot,
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let w = receipt.work.ok_or("no contact observation on bypass")?;
        let r = self
            .resources
            .as_ref()
            .ok_or("contact scratch unavailable")?;
        if self
            .committed
            .as_ref()
            .is_none_or(|p| p.frame != w.current() || p.slot != receipt.slot)
            || id(&receipt.texture)? != id(&r.output.tex)?
        {
            return Err("old contact receipt cannot label overwritten scratch".into());
        }
        let i = receipt.slot;
        Ok(Observed {
            masks: self.g.floats(&r.masks[i])?,
            direct: self.g.floats(&r.direct[i])?,
            fresh: self.g.floats(&r.fresh)?,
            hit: self.g.floats(&r.hit[i])?,
            trace_diagnostic: self.g.floats(&r.trace_diagnostic)?,
            resolved: self.g.floats(&r.resolved[i])?,
            diagnostic: self.g.floats(&r.diagnostic)?,
            composite: self.g.floats(&r.output)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self
            .resources
            .as_ref()
            .ok_or("no contact retained output")?;
        unsafe {
            self.g.ctx.ClearUnorderedAccessViewFloat(
                r.output.uav.as_ref().ok_or("contact output")?,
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
                    .ok_or("no contact retained output")?
                    .output,
            )?
            .iter()
            .all(|&x| x == [17., 18., 19., 0.25]))
    }
    /// Real native positive-conditioned hostile-wire and independent direct temporal
    /// witnesses. Separate scratch, not a successful owner Lab receipt.
    pub fn defence(&self, mut f: Frame) -> R<()> {
        let g = self.g;
        f.geometry.extent = [8, 3];
        let e = f.geometry.extent;
        f.settings.quality = contact::Quality::High;
        f.settings.to_light = [0.6, 0., -0.8];
        f.geometry.origin = [0.; 3];
        let r = Resources::new(g, f, self.pack)?;
        let rgba = || Tex::new(g, e, Kind::Input, None);
        let p = f.geometry.projection;
        let device_depth = |z: f32| {
            ((f64::from(p.far) / (f64::from(p.far) - f64::from(p.near)))
                * (1. - f64::from(p.near) / f64::from(z))) as f32
        };
        let mut depths = [device_depth(6.); 24];
        depths[12] = device_depth(5.);
        let db: Vec<_> = depths.iter().flat_map(|x| x.to_le_bytes()).collect();
        let depth = Tex::new(g, e, Kind::Depth, Some(&db))?;
        let normals = [[0., 0., -1., 1.]; 24];
        let mut masks = [[1., 0., 1., 0.]; 24];
        masks[12] = [0., 1., 1., 0.];
        let direct = [[0.5, 0.5, 0.5, 0.]; 24];
        let bases = [[1., 1., 1., 1.]; 24];
        let n = rgba()?;
        n.upload(g, &normals)?;
        r.masks[0].upload(g, &masks)?;
        let base = rgba()?;
        base.upload(g, &bases)?;
        r.direct[0].upload(g, &direct)?;
        let run = |wire: &[u8; contact::TRACE_BYTES]| -> R<(Image, Image, Image)> {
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
                    r.masks[0].read_view()?,
                    r.direct[0].read_view()?,
                    base.read_view()?,
                ],
                [
                    r.fresh.write_view()?,
                    r.hit[0].write_view()?,
                    r.trace_diagnostic.write_view()?,
                ],
                e,
            );
            Ok((
                g.floats(&r.fresh)?,
                g.floats(&r.hit[0])?,
                g.floats(&r.trace_diagnostic)?,
            ))
        };
        let wire = f.trace_constants().map_err(|why| format!("{why:?}"))?;
        let positive = run(&wire)?;
        let expected = contact::trace(
            f,
            [3, 1],
            contact::Surface {
                depth: &depths,
                normals: &normals,
                masks: &masks,
                direct: &direct,
                base: &bases,
            },
        )
        .map_err(|why| format!("{why:?}"))?;
        if expected.hit[..2] != [4., 1.]
            || expected.diagnostic[1] < 4.
            || positive.1[11][..2] != [4., 1.]
            || positive.1[11][3] != 1.
            || positive.0[11][0] >= 1.
            || positive.2[11] != expected.diagnostic.map(|x| x as f32)
            || positive.0[11]
                .iter()
                .zip(expected.shade)
                .any(|(&a, b)| (f64::from(a) - b).abs() > 0.0004)
        {
            return Err("native same-caster metric refinement lacked real positive witness".into());
        }
        let neutral = |out: &(Image, Image, Image)| {
            out.0.iter().all(|&v| v == [1., 0., 0., 0.]) && out.1.iter().all(|&v| v == [0.; 4])
        };
        for (i, v) in [
            (0, f32::NAN.to_bits()),
            (4, 0f32.to_bits()),
            (5, 0.5f32.to_bits()),
            (7, 0x80000001),
            (8, 0f32.to_bits()),
            (9, 1f32.to_bits()),
            (10, 1f32.to_bits()),
            (14, 17),
            (15, 5),
        ] {
            let mut bad = wire;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            unsafe {
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.fresh.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
            }
            let out = run(&bad)?;
            if !neutral(&out) {
                return Err("positive-capable actual contact accepted malformed wire".into());
            }
        }
        let mut no_caster = masks;
        no_caster[12] = [0.; 4];
        r.masks[0].upload(g, &no_caster)?;
        if !neutral(&run(&wire)?) {
            return Err("unknown actual caster gave contact shadow".into());
        }
        r.masks[0].upload(g, &masks)?;
        r.direct[0].upload(g, &[[f32::from_bits(0x80000001), 0.5, 0.5, 0.]; 24])?;
        if !neutral(&run(&wire)?) {
            return Err("invalid actual direct authority accepted contact shadow".into());
        }
        // A tiny positive direct component exceeds exact zero base despite FTZ;
        // the whole decomposition is unknown, even when other RGB are positive.
        base.upload(g, &[[0., 1., 1., 1.]; 24])?;
        r.direct[0].upload(g, &[[f32::from_bits(1), 0.5, 0.5, 0.]; 24])?;
        if !neutral(&run(&wire)?) {
            return Err(
                "positive-subnormal direct exceeded raw zero base but traced shadow".into(),
            );
        }
        base.upload(g, &bases)?;
        r.direct[0].upload(g, &direct)?;
        if run(&wire)? != positive {
            return Err("restored positive contact trace changed".into());
        }
        let mut wrong_extent = wire;
        wrong_extent[48..52].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx
                .ClearUnorderedAccessViewFloat(r.fresh.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
        }
        if run(&wrong_extent)?
            .0
            .iter()
            .any(|&v| v != [7., 8., 9., 10.])
        {
            return Err("wrong contact extent overwrote native sentinel".into());
        }
        // Direct actual history both receiver and blocker must reproject and remain
        // valid. A neighboring malformed or distinct actual mask cannot open clamp.
        let projection = gge_shader_pack::ao::Projection {
            near: 1.,
            far: 4.,
            tan_half_fov: [1., 1.],
        };
        let db: Vec<_> = (0..24).flat_map(|_| 0.75f32.to_le_bytes()).collect();
        let depth = Tex::new(g, e, Kind::Depth, Some(&db))?;
        let missing: Vec<_> = (0..24).flat_map(|_| 1f32.to_le_bytes()).collect();
        let missing_depth = Tex::new(g, e, Kind::Depth, Some(&missing))?;
        let z = gge_shader_pack::ao::reconstruct(projection, e, [4, 1], 0.75)
            .map_err(|why| format!("{why:?}"))?
            .ok_or("contact direct metric position")?[2] as f32;
        let m = [1., 1., 1., 0.];
        let normal = [0., 0., -1., 1.];
        r.masks[0].upload(g, &[m; 24])?;
        let fresh = [0.75, 0.5, 1., 0.];
        let mut shade = [fresh; 24];
        shade[10][0] = 0.5;
        let hit = [4., 1., z, 1.];
        r.fresh.upload(g, &shade)?;
        r.hit[0].upload(g, &[hit; 24])?;
        let old_shadow = rgba()?;
        let old_hit = rgba()?;
        let old_n = rgba()?;
        let mv = rgba()?;
        let old = [0.625, 0.5, 1., 0.];
        let motion = [[0., 0., 1., 4.]; 24];
        let mut wire = [0u8; contact::RESOLVE_BYTES];
        for (i, v) in [
            1f32.to_bits(),
            4f32.to_bits(),
            1f32.to_bits(),
            1f32.to_bits(),
            0,
            0,
            0,
            contact::HISTORY_WEIGHT.to_bits(),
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
        struct Prior<'a> {
            depth: &'a Tex,
            normal: [f32; 4],
            mask: [f32; 4],
            shadow: [f32; 4],
            hit: [f32; 4],
            motion: &'a [[f32; 4]; 24],
        }
        let run = |wire: &[u8; contact::RESOLVE_BYTES], p: Prior<'_>| -> R<[[f32; 4]; 2]> {
            old_n.upload(g, &[p.normal; 24])?;
            r.masks[1].upload(g, &[p.mask; 24])?;
            old_shadow.upload(g, &[p.shadow; 24])?;
            old_hit.upload(g, &[p.hit; 24])?;
            mv.upload(g, p.motion)?;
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
                    r.masks[0].read_view()?,
                    mv.read_view()?,
                    old_shadow.read_view()?,
                    old_hit.read_view()?,
                    p.depth.read_view()?,
                    old_n.read_view()?,
                    r.masks[1].read_view()?,
                ],
                [r.resolved[0].write_view()?, r.diagnostic.write_view()?],
                e,
            );
            Ok([g.floats(&r.resolved[0])?[11], g.floats(&r.diagnostic)?[11]])
        };
        let good = || Prior {
            depth: &depth,
            normal,
            mask: m,
            shadow: old,
            hit,
            motion: &motion,
        };
        let accepted = [
            [0.671875, 0.5, 1., 0.],
            [contact::HISTORY_WEIGHT, 3., 1., 4.],
        ];
        if run(&wire, good())? != accepted {
            return Err("actual native contact history did not integrate qualified blocker".into());
        }
        let mut moved = motion;
        moved[11][0] = 0.015625;
        if run(
            &wire,
            Prior {
                motion: &moved,
                ..good()
            },
        )? != accepted
        {
            return Err("native contact exact 1/8-pixel boundary refused".into());
        }
        moved[11][0] = 0.0157;
        if run(
            &wire,
            Prior {
                motion: &moved,
                ..good()
            },
        )? != [fresh, [0., -1., -1., 1.]]
        {
            return Err("native contact invalid receiver motion admitted".into());
        }
        moved = motion;
        moved[12] = [0., 0., 0., 3.];
        if run(
            &wire,
            Prior {
                motion: &moved,
                ..good()
            },
        )? != [fresh, [0., -1., -1., 2.]]
        {
            return Err("native contact invalid blocker motion admitted".into());
        }
        for p in [
            Prior {
                depth: &missing_depth,
                ..good()
            },
            Prior {
                normal: [0., 1., 0., 1.],
                ..good()
            },
            Prior {
                mask: [0., 1., 1., 0.],
                ..good()
            },
        ] {
            if run(&wire, p)? != [fresh, [0., -1., -1., 1.]] {
                return Err("native contact geometry/mask rejected prior changed fresh".into());
            }
        }
        for p in [
            Prior {
                hit: [5., 1., z, 1.],
                ..good()
            },
            Prior {
                shadow: [0.25, 0.5, 1., 0.],
                ..good()
            },
            Prior {
                shadow: [0.625, 1., 1., 0.],
                ..good()
            },
            Prior {
                shadow: [f32::NAN, 0.5, 1., 0.],
                ..good()
            },
        ] {
            if run(&wire, p)? != [fresh, [0., -1., -1., 3.]] {
                return Err("native contact wrong old blocker/visibility/distance admitted".into());
            }
        }
        let mut hits = [hit; 24];
        hits[10] = [5., 1., z, 1.];
        r.hit[0].upload(g, &hits)?;
        let mut caster = [m; 24];
        caster[13] = [0., 1., 1., 0.];
        r.masks[0].upload(g, &caster)?;
        if run(&wire, good())? != [fresh, [contact::HISTORY_WEIGHT, 3., 1., 4.]] {
            return Err("other same-plane caster mask widened contact clamp".into());
        }
        r.hit[0].upload(g, &[hit; 24])?;
        for tiny in [1u32, 0x80000001u32] {
            let mut receiver = [m; 24];
            receiver[10][3] = f32::from_bits(tiny);
            r.masks[0].upload(g, &receiver)?;
            if run(&wire, good())? != [fresh, [contact::HISTORY_WEIGHT, 3., 1., 4.]] {
                return Err(
                    "nonzero raw reserved neighbor mask enlarged contact clamp through FTZ".into(),
                );
            }
        }
        r.masks[0].upload(g, &[m; 24])?;
        hits[11] = [3., 1., z, 1.];
        r.hit[0].upload(g, &hits)?;
        if run(&wire, good())? != [[1., 0., 0., 0.], [0., -1., -1., 0.]] {
            return Err("malformed current self-blocker retained old shadow".into());
        }
        r.masks[0].upload(g, &[m; 24])?;
        r.hit[0].upload(g, &[hit; 24])?;
        let mut lit = shade;
        lit[11] = [1., 0., 0., 0.];
        r.fresh.upload(g, &lit)?;
        if run(&wire, good())? != [[1., 0., 0., 0.], [0., -1., -1., 0.]] {
            return Err("new lit receiver resurrected old shadow".into());
        }
        r.fresh.upload(g, &shade)?;
        for (i, v) in [
            (7, 1f32.to_bits()),
            (7, 0.5f32.to_bits()),
            (10, f32::NAN.to_bits()),
            (11, 1f32.to_bits()),
            (11, 1),
            (11, 0x80000001),
            (14, 2),
            (15, 1),
        ] {
            let mut bad = wire;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            if run(&bad, good())? != [fresh, [0., -1., -1., 0.]] {
                return Err("malformed contact history wire retained old blocker".into());
            }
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
        if run(&bad, good())? != [[7., 8., 9., 10.], [11., 12., 13., 14.]] {
            return Err("wrong contact temporal dimensions overwrote sentinel".into());
        }
        let raw = [-0.0, f32::from_bits(1), 0.5, -0.0f32];
        base.upload(g, &[raw; 24])?;
        r.direct[0].upload(g, &[[0., 0., 0.25, 0.]; 24])?;
        r.resolved[0].upload(g, &[[0.5, 0.5, 1., 0.]; 24])?;
        let compose = || -> R<Image> {
            dispatch(
                g,
                &r.composite,
                None,
                [
                    base.read_view()?,
                    r.direct[0].read_view()?,
                    r.masks[0].read_view()?,
                    r.resolved[0].read_view()?,
                ],
                [r.output.write_view()?],
                e,
            );
            g.floats(&r.output)
        };
        let want = [-0.0, f32::from_bits(1), 0.375, -0.0f32].map(f32::to_bits);
        if compose()?.iter().any(|v| v.map(f32::to_bits) != want) {
            return Err(
                "contact changed inactive signed-zero/subnormal or direct-only/alpha".into(),
            );
        }
        r.direct[0].upload(g, &[[0., 0., 1., 0.]; 24])?;
        if compose()?
            .iter()
            .any(|v| v.map(f32::to_bits) != raw.map(f32::to_bits))
        {
            return Err("invalid direct decomposition changed original".into());
        }
        let split = [0., 1., 1., 0.5f32];
        base.upload(g, &[split; 24])?;
        r.direct[0].upload(g, &[[f32::from_bits(1), 0.5, 0.5, 0.]; 24])?;
        if compose()?
            .iter()
            .any(|v| v.map(f32::to_bits) != split.map(f32::to_bits))
        {
            return Err(
                "native positive-subnormal direct greater than zero base dimmed other channels"
                    .into(),
            );
        }
        let spoof = Tex {
            tex: r.fresh.tex.clone(),
            srv: r.hit[0].srv.clone(),
            uav: r.fresh.uav.clone(),
            rtv: None,
            dsv: None,
        };
        if spoof.evidence(g).is_ok() {
            return Err("contact admitted foreign native SRV".into());
        }
        Ok(())
    }
}
