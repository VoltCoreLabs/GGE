//! Owner-private serialized native source loan and explicit source authority, with
//! exact native identities and old diagnostic receipt protection.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer::{Loan, Slot},
};
use gge_shader_pack::{
    DiffuseOwnedPack,
    diffuse::{self, Action, Frame, Inputs, Pass, Proven, Role, Work},
};
use windows::{Win32::Graphics::Direct3D11::*, core::IUnknown};
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    gather: ID3D11ComputeShader,
    temporal: ID3D11ComputeShader,
    composite: ID3D11ComputeShader,
    gather_cb: ID3D11Buffer,
    resolve_cb: ID3D11Buffer,
    direct: [Tex; 2],
    albedo: [Tex; 2],
    sky: [Tex; 2],
    fresh_bounce: Tex,
    fresh_sky: Tex,
    gather_diagnostic: Tex,
    bounce: [Tex; 2],
    skylight: [Tex; 2],
    diagnostic: Tex,
    output: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, p: &DiffuseOwnedPack) -> R<Self> {
        let e = f.geometry.extent;
        let layer = || Tex::new(g, e, Kind::Compute, None);
        let input = || Tex::new(g, e, Kind::Input, None);
        let output = || Tex::new(g, e, Kind::Output, None);
        Ok(Self {
            extent: e,
            generation: f.geometry.stamp.generation,
            gather: g.cs(&p.gather)?,
            temporal: g.cs(&p.temporal)?,
            composite: g.cs(&p.composite)?,
            gather_cb: g.buffer(
                diffuse::GATHER_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            resolve_cb: g.buffer(
                diffuse::RESOLVE_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            direct: [input()?, input()?],
            albedo: [input()?, input()?],
            sky: [input()?, input()?],
            fresh_bounce: layer()?,
            fresh_sky: layer()?,
            gather_diagnostic: output()?,
            bounce: [layer()?, layer()?],
            skylight: [layer()?, layer()?],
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
    direct: IUnknown,
    albedo: IUnknown,
    sky: IUnknown,
}
impl Committed {
    fn matches(&self, f: gge_shader_pack::ao::Frame, previous: &Slot, r: &Resources) -> R<bool> {
        Ok(self.frame.geometry == f
            && self.depth == id(&previous.depth.tex)?
            && self.normal == id(&previous.normal.tex)?
            && self.direct == id(&r.direct[self.slot].tex)?
            && self.albedo == id(&r.albedo[self.slot].tex)?
            && self.sky == id(&r.sky[self.slot].tex)?)
    }
}
pub(super) struct Receipt {
    pub texture: ID3D11Texture2D,
    pub work: Option<Work>,
    slot: usize,
}
#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub direct: Image,
    pub albedo: Image,
    pub sky: Image,
    pub fresh_bounce: Image,
    pub fresh_sky: Image,
    pub gather_diagnostic: Image,
    pub bounce: Image,
    pub skylight: Image,
    pub diagnostic: Image,
    pub composite: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a DiffuseOwnedPack,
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
    pub fn new(g: &'a Gpu, pack: &'a DiffuseOwnedPack) -> Self {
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
            return Err("retagged diffuse geometry loan".into());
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
            return Err("stale diffuse request before any mutation".into());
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
            .map_err(|why| format!("diffuse settings {why:?}"))?;
        if f.settings.lane_mask() == 0 {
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
        let r = self.resources.as_ref().ok_or("no diffuse resources")?;
        let slot = 1 - self.last_slot;
        let v = |t: &Tex| t.evidence(g);
        let proof = |t: &Tex, role: Role| {
            v(t).map(|view| Proven {
                stamp: geo.stamp,
                role,
                view,
            })
        };
        let (direct, albedo, sky) = (&r.direct[slot], &r.albedo[slot], &r.sky[slot]);
        let inputs = Inputs {
            depth: proof(&s.depth, Role::Depth)?,
            normal: proof(&s.normal, Role::WorldNormal)?,
            direct: proof(direct, Role::DirectRadiance)?,
            albedo: proof(albedo, Role::DiffuseAlbedo)?,
            sky: proof(sky, Role::ExplicitSky)?,
            base: proof(&s.original, Role::LinearBase)?,
            motion: if matching_native && motion_enabled && !reallocate {
                Some(proof(&s.motion, Role::Motion)?)
            } else {
                None
            },
        };
        let Action::Gather(work) =
            diffuse::select(true, f, Some(inputs), previous.as_ref().map(|p| p.frame))
                .map_err(|why| format!("diffuse admission {why:?}"))?
        else {
            return Ok(bypass());
        };
        let check = |p, views: &[gge_shader_pack::ao::View]| {
            diffuse::validate_views(e, p, views)
                .map_err(|x| format!("diffuse exact binding roles {x:?}"))
        };
        check(
            Pass::Gather,
            &[
                v(&s.depth)?,
                v(&s.normal)?,
                v(direct)?,
                v(albedo)?,
                v(sky)?,
                v(&r.fresh_bounce)?,
                v(&r.fresh_sky)?,
                v(&r.gather_diagnostic)?,
            ],
        )?;
        let (motion, old_b, old_s, old_depth, old_normal, old_albedo) = if work.prior().is_some() {
            let (prior, old) = source
                .previous()
                .ok_or("missing exact diffuse predecessor")?;
            let old_index = previous.as_ref().ok_or("no diffuse committed")?.slot;
            if old_index == slot || Some(prior) != work.prior().map(|p| p.geometry) {
                return Err("diffuse predecessor slot/congruence".into());
            }
            check(
                Pass::HistoryResolve,
                &[
                    v(&r.fresh_bounce)?,
                    v(&r.fresh_sky)?,
                    v(&s.depth)?,
                    v(&s.normal)?,
                    v(albedo)?,
                    v(&s.motion)?,
                    v(&r.bounce[old_index])?,
                    v(&r.skylight[old_index])?,
                    v(&old.depth)?,
                    v(&old.normal)?,
                    v(&r.albedo[old_index])?,
                    v(&r.bounce[slot])?,
                    v(&r.skylight[slot])?,
                    v(&r.diagnostic)?,
                ],
            )?;
            (
                s.motion.read_view()?,
                r.bounce[old_index].read_view()?,
                r.skylight[old_index].read_view()?,
                old.depth.read_view()?,
                old.normal.read_view()?,
                r.albedo[old_index].read_view()?,
            )
        } else {
            check(
                Pass::FreshResolve,
                &[
                    v(&r.fresh_bounce)?,
                    v(&r.fresh_sky)?,
                    v(&s.depth)?,
                    v(&s.normal)?,
                    v(albedo)?,
                    v(&r.bounce[slot])?,
                    v(&r.skylight[slot])?,
                    v(&r.diagnostic)?,
                ],
            )?;
            (None, None, None, None, None, None)
        };
        check(
            Pass::Composite,
            &[
                v(&s.original)?,
                v(&r.bounce[slot])?,
                v(&r.skylight[slot])?,
                v(&r.output)?,
            ],
        )?;
        let committed = Committed {
            frame: f,
            slot,
            depth: id(&s.depth.tex)?,
            normal: id(&s.normal.tex)?,
            direct: id(&direct.tex)?,
            albedo: id(&albedo.tex)?,
            sky: id(&sky.tex)?,
        };
        let ga = f.gather_constants().map_err(|x| format!("{x:?}"))?;
        let re = work.resolve_constants();
        let a = [
            s.depth.read_view()?,
            s.normal.read_view()?,
            direct.read_view()?,
            albedo.read_view()?,
            sky.read_view()?,
        ];
        let aw = [
            r.fresh_bounce.write_view()?,
            r.fresh_sky.write_view()?,
            r.gather_diagnostic.write_view()?,
        ];
        let b = [
            r.fresh_bounce.read_view()?,
            r.fresh_sky.read_view()?,
            s.depth.read_view()?,
            s.normal.read_view()?,
            albedo.read_view()?,
            motion,
            old_b,
            old_s,
            old_depth,
            old_normal,
            old_albedo,
        ];
        let bw = [
            r.bounce[slot].write_view()?,
            r.skylight[slot].write_view()?,
            r.diagnostic.write_view()?,
        ];
        let c = [
            s.original.read_view()?,
            r.bounce[slot].read_view()?,
            r.skylight[slot].read_view()?,
        ];
        let cw = [r.output.write_view()?];
        let (d, a0, s0) = chart::chart(f);
        direct.upload(g, &d)?;
        albedo.upload(g, &a0)?;
        sky.upload(g, &s0)?;
        // SAFETY: exact checked byte lengths of owned constant buffers.
        unsafe {
            g.ctx
                .UpdateSubresource(&r.gather_cb, 0, None, ga.as_ptr().cast(), 0, 0);
            g.ctx
                .UpdateSubresource(&r.resolve_cb, 0, None, re.as_ptr().cast(), 0, 0);
        }
        dispatch(g, &r.gather, Some(&r.gather_cb), a, aw, e);
        dispatch(g, &r.temporal, Some(&r.resolve_cb), b, bw, e);
        dispatch(g, &r.composite, None, c, cw, e);
        g.device_ok()?;
        self.dispatches = self
            .dispatches
            .checked_add(3)
            .ok_or("diffuse dispatch overflow")?;
        self.last_slot = slot;
        self.committed = Some(committed);
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(work),
            slot,
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let w = receipt.work.ok_or("no diffuse observation on bypass")?;
        let r = self
            .resources
            .as_ref()
            .ok_or("diffuse scratch unavailable")?;
        if self
            .committed
            .as_ref()
            .is_none_or(|p| p.frame != w.current() || p.slot != receipt.slot)
            || id(&receipt.texture)? != id(&r.output.tex)?
        {
            return Err("old diffuse receipt cannot label overwritten scratch".into());
        }
        let i = receipt.slot;
        Ok(Observed {
            direct: self.g.floats(&r.direct[i])?,
            albedo: self.g.floats(&r.albedo[i])?,
            sky: self.g.floats(&r.sky[i])?,
            fresh_bounce: self.g.floats(&r.fresh_bounce)?,
            fresh_sky: self.g.floats(&r.fresh_sky)?,
            gather_diagnostic: self.g.floats(&r.gather_diagnostic)?,
            bounce: self.g.floats(&r.bounce[i])?,
            skylight: self.g.floats(&r.skylight[i])?,
            diagnostic: self.g.floats(&r.diagnostic)?,
            composite: self.g.floats(&r.output)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self
            .resources
            .as_ref()
            .ok_or("no diffuse retained output")?;
        unsafe {
            self.g.ctx.ClearUnorderedAccessViewFloat(
                r.output.uav.as_ref().ok_or("diffuse output")?,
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
                    .ok_or("no diffuse retained output")?
                    .output,
            )?
            .iter()
            .all(|&x| x == [17., 18., 19., 0.25]))
    }
    /// Reuse a genuinely positive, actual owned D32/MRT scene in *separate* diagnostic
    /// resources. Thus malformed-wire neutral output is not vacuous on unknown/NaN sources,
    /// and this never mutates the committed production-like test receipt's scratch.
    pub fn positive_gather_defence(&self, f: Frame, source: &Loan<'_>) -> R<()> {
        if f.geometry != source.frame() {
            return Err("positive wire fixture geometry retag".into());
        }
        let g = self.g;
        let e = f.geometry.extent;
        let scene = source.current();
        let r = Resources::new(g, f, self.pack)?;
        let d = &r.direct[0];
        let a = &r.albedo[0];
        let sky = &r.sky[0];
        let (direct, albedo, sky_chart) = chart::chart(f);
        d.upload(g, &direct)?;
        a.upload(g, &albedo)?;
        sky.upload(g, &sky_chart)?;
        let run = |wire: &[u8; diffuse::GATHER_BYTES]| -> R<(Image, Image, Image)> {
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.gather_cb, 0, None, wire.as_ptr().cast(), 0, 0);
            }
            dispatch(
                g,
                &r.gather,
                Some(&r.gather_cb),
                [
                    scene.depth.read_view()?,
                    scene.normal.read_view()?,
                    d.read_view()?,
                    a.read_view()?,
                    sky.read_view()?,
                ],
                [
                    r.fresh_bounce.write_view()?,
                    r.fresh_sky.write_view()?,
                    r.gather_diagnostic.write_view()?,
                ],
                e,
            );
            Ok((
                g.floats(&r.fresh_bounce)?,
                g.floats(&r.fresh_sky)?,
                g.floats(&r.gather_diagnostic)?,
            ))
        };
        let wire = f.gather_constants().map_err(|why| format!("{why:?}"))?;
        let baseline = run(&wire)?;
        let positive = |v: &Image| v.iter().any(|a| a[..3].iter().any(|&v| v > 0.));
        if !positive(&baseline.0) || !positive(&baseline.1) || !baseline.2.iter().any(|a| a[2] > 0.)
        {
            return Err(
                "native malformed-wire witness lacks actual nonzero bounce+sky+occlusion".into(),
            );
        }
        let count = (e[0] * e[1]) as usize;
        for (i, v) in [
            (0, f32::NAN.to_bits()),
            (4, 0f32.to_bits()),
            (5, 1f32.to_bits()),
            (6, (-1f32).to_bits()),
            (7, f32::NAN.to_bits()),
            (10, 7),
            (11, 3),
        ] {
            let mut bad = wire;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            unsafe {
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.fresh_bounce.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.fresh_sky.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.gather_diagnostic.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
            }
            let out = run(&bad)?;
            if out
                .0
                .iter()
                .chain(&out.1)
                .chain(&out.2)
                .any(|&p| p != [0.; 4])
            {
                return Err(
                    "malformed gather wire produced light on genuine positive-capable geometry"
                        .into(),
                );
            }
        }
        let mut tiny = wire;
        tiny[24..28].copy_from_slice(&1u32.to_le_bytes());
        tiny[28..32].copy_from_slice(&0x007fffffu32.to_le_bytes());
        let tiny_out = run(&tiny)?;
        if tiny_out
            .0
            .iter()
            .chain(&tiny_out.1)
            .chain(&tiny_out.2)
            .any(|&p| p != [0.; 4])
        {
            return Err("native direct positive-subnormal strength was not neutral".into());
        }
        // A raw negative subnormal must not become an authorized -0 under SM5 FTZ;
        // the other channel/strength remains genuinely positive in these witnesses.
        let neg = f32::from_bits(0x80000001);
        let mut neg_strength = wire;
        neg_strength[24..28].copy_from_slice(&neg.to_le_bytes());
        let invalid_strength = run(&neg_strength)?;
        if invalid_strength
            .0
            .iter()
            .chain(&invalid_strength.1)
            .chain(&invalid_strength.2)
            .any(|&v| v != [0.; 4])
        {
            return Err("negative-subnormal strength admitted other positive lane".into());
        }
        let mut neg_strength = wire;
        neg_strength[28..32].copy_from_slice(&neg.to_le_bytes());
        let invalid_strength = run(&neg_strength)?;
        if invalid_strength
            .0
            .iter()
            .chain(&invalid_strength.1)
            .chain(&invalid_strength.2)
            .any(|&v| v != [0.; 4])
        {
            return Err("negative-subnormal sky strength admitted other positive lane".into());
        }
        d.upload(g, &vec![[neg, 0.5, 0.5, 1.]; count])?;
        let invalid_direct = run(&wire)?;
        if invalid_direct.0.iter().any(|&v| v != [0.; 4]) || invalid_direct.1 != baseline.1 {
            return Err("negative-subnormal direct accepted positive other color channels".into());
        }
        d.upload(g, &direct)?;
        a.upload(g, &vec![[neg, 0.5, 0.5, 1.]; count])?;
        let invalid_albedo = run(&wire)?;
        if invalid_albedo
            .0
            .iter()
            .chain(&invalid_albedo.1)
            .chain(&invalid_albedo.2)
            .any(|&v| v != [0.; 4])
        {
            return Err("negative-subnormal albedo accepted positive other channels".into());
        }
        a.upload(g, &albedo)?;
        sky.upload(g, &vec![[neg, 0.5, 0.5, 1.]; count])?;
        let invalid_sky = run(&wire)?;
        if invalid_sky.1.iter().any(|&v| v != [0.; 4]) || !positive(&invalid_sky.0) {
            return Err("negative-subnormal sky accepted positive other color channels".into());
        }
        sky.upload(g, &sky_chart)?;
        d.upload(g, &vec![[f32::NAN, 0., 0., 1.]; count])?;
        let invalid_direct = run(&wire)?;
        if invalid_direct.0.iter().any(|&v| v != [0.; 4]) || invalid_direct.1 != baseline.1 {
            return Err(
                "invalid actual direct authority produced bounce or altered independent sky".into(),
            );
        }
        d.upload(g, &direct)?;
        sky.upload(g, &vec![[0.; 4]; count])?;
        let invalid_sky = run(&wire)?;
        if invalid_sky.1.iter().any(|&v| v != [0.; 4]) || !positive(&invalid_sky.0) {
            return Err(
                "unqualified actual sky produced light or disabled unrelated qualified bounce"
                    .into(),
            );
        }
        sky.upload(g, &sky_chart)?;
        if run(&wire)? != baseline {
            return Err(
                "valid gather did not recover exact baseline after defensive probes".into(),
            );
        }
        Ok(())
    }
    /// Direct native defensive witnesses, not accepted Lab frames.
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
        let db: Vec<_> = (0..24).flat_map(|_| 0.75f32.to_le_bytes()).collect();
        let depth = Tex::new(g, e, Kind::Depth, Some(&db))?;
        let missing: Vec<_> = (0..24).flat_map(|_| 1f32.to_le_bytes()).collect();
        let missing_depth = Tex::new(g, e, Kind::Depth, Some(&missing))?;
        let normal = [0., 0., -1., 1.];
        let alb = [0.625, 0.5, 0.375, 1.];
        let n = rgba()?;
        n.upload(g, &[normal; 24])?;
        r.albedo[0].upload(g, &[alb; 24])?;
        let old_n = rgba()?;
        let mv = rgba()?;
        let old_b = rgba()?;
        let old_s = rgba()?;
        let b = [0.125, 0.25, 0.375, 4.];
        let sky = [0.25, 0.125, 0.0625, 2.];
        let mut b0 = [b; 24];
        b0[10][0] = 0.25;
        let mut sky0 = [sky; 24];
        sky0[10][0] = 0.375;
        r.fresh_bounce.upload(g, &b0)?;
        r.fresh_sky.upload(g, &sky0)?;
        let pb = [0.15625, 0.25, 0.375, 4.];
        let ps = [0.3125, 0.125, 0.0625, 2.];
        let motion = [[0., 0., 1., 4.]; 24];
        let mut wire = [0u8; diffuse::RESOLVE_BYTES];
        for (i, v) in [
            1f32.to_bits(),
            4f32.to_bits(),
            1f32.to_bits(),
            1f32.to_bits(),
            0,
            0,
            0,
            diffuse::HISTORY_WEIGHT.to_bits(),
            0,
            0,
            0,
            0,
            8,
            3,
            1,
            3,
        ]
        .into_iter()
        .enumerate()
        {
            wire[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        struct Prior<'a> {
            depth: &'a Tex,
            normal: [f32; 4],
            albedo: [f32; 4],
            bounce: [f32; 4],
            sky: [f32; 4],
            motion: &'a [[f32; 4]; 24],
        }
        let run = |wire: &[u8; diffuse::RESOLVE_BYTES], p: Prior<'_>| -> R<[[f32; 4]; 3]> {
            old_n.upload(g, &[p.normal; 24])?;
            r.albedo[1].upload(g, &[p.albedo; 24])?;
            old_b.upload(g, &[p.bounce; 24])?;
            old_s.upload(g, &[p.sky; 24])?;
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
                    r.fresh_bounce.read_view()?,
                    r.fresh_sky.read_view()?,
                    depth.read_view()?,
                    n.read_view()?,
                    r.albedo[0].read_view()?,
                    mv.read_view()?,
                    old_b.read_view()?,
                    old_s.read_view()?,
                    p.depth.read_view()?,
                    old_n.read_view()?,
                    r.albedo[1].read_view()?,
                ],
                [
                    r.bounce[0].write_view()?,
                    r.skylight[0].write_view()?,
                    r.diagnostic.write_view()?,
                ],
                e,
            );
            Ok([
                g.floats(&r.bounce[0])?[11],
                g.floats(&r.skylight[0])?[11],
                g.floats(&r.diagnostic)?[11],
            ])
        };
        let good = || Prior {
            depth: &depth,
            normal,
            albedo: alb,
            bounce: pb,
            sky: ps,
            motion: &motion,
        };
        let expected_b = [0.14453125, 0.25, 0.375, 4.];
        let expected_s = [0.2890625, 0.125, 0.0625, 2.];
        let accepted = [expected_b, expected_s, [3., 1., 4., 4.]];
        if run(&wire, good())? != accepted {
            return Err("diffuse native dual-lane prior integration incorrect".into());
        }
        let mut invalid_receiver = [normal; 24];
        invalid_receiver[11] = [0., 0., 1., 1.];
        n.upload(g, &invalid_receiver)?;
        if run(&wire, good())? != [[0.; 4], [0.; 4], [-1., -1., 0., 0.]] {
            return Err("back-facing current receiver admitted diffuse radiance".into());
        }
        n.upload(g, &[normal; 24])?;
        let mut p = good();
        p.sky = [1., 0.125, 0.0625, 2.];
        if run(&wire, p)? != [expected_b, sky, [3., 1., 4., 3.]] {
            return Err("sky illumination rejection contaminated bounce".into());
        }
        let mut p = good();
        p.bounce = [0.15625, 0.25, 0.375, 13.];
        if run(&wire, p)? != [b, expected_s, [3., 1., 3., 4.]] {
            return Err("bounce support rejection contaminated sky".into());
        }
        let mut p = good();
        p.sky = [f32::NAN, 0.125, 0.0625, 2.];
        if run(&wire, p)? != [expected_b, sky, [3., 1., 4., 3.]] {
            return Err("invalid prior sky contaminated bounce".into());
        }
        let mut m = motion;
        m[11][0] = 0.015625;
        let mut p = good();
        p.motion = &m;
        if run(&wire, p)? != accepted {
            return Err("diffuse actual 1/8-pixel boundary should admit".into());
        }
        m[11][0] = 0.0157;
        let mut p = good();
        p.motion = &m;
        if run(&wire, p)? != [b, sky, [-1., -1., 1., 1.]] {
            return Err("diffuse actual outside 1/8-pixel boundary admitted".into());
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
                albedo: [0.5, 0.5, 0.375, 1.],
                ..good()
            },
        ] {
            if run(&wire, p)? != [b, sky, [-1., -1., 2., 2.]] {
                return Err("diffuse prior geometry/albedo reject failed".into());
            }
        }
        let mut miss = sky0;
        miss[11] = [0.; 4];
        r.fresh_sky.upload(g, &miss)?;
        if run(&wire, good())? != [expected_b, [0.; 4], [3., 1., 4., 0.]] {
            return Err("old sky resurrected unsupported current lane".into());
        }
        r.fresh_sky.upload(g, &sky0)?;
        let mut disabled = wire;
        disabled[60..64].copy_from_slice(&1u32.to_le_bytes());
        if run(&disabled, good())? != [expected_b, [0.; 4], [3., 1., 4., 0.]] {
            return Err("disabled sky lane accepted injected fresh/history".into());
        }
        for (index, value) in [
            (7, 1f32.to_bits()),
            (10, f32::NAN.to_bits()),
            (11, 1f32.to_bits()),
            (14, 2),
        ] {
            let mut bad = wire;
            bad[4 * index..4 * index + 4].copy_from_slice(&value.to_le_bytes());
            if run(&bad, good())? != [b, sky, [-1., -1., 0., 0.]] {
                return Err("malformed diffuse history wire admitted old radiance".into());
            }
        }
        let mut invalid_mask = wire;
        invalid_mask[60..64].copy_from_slice(&4u32.to_le_bytes());
        if run(&invalid_mask, good())? != [[0.; 4], [0.; 4], [-1., -1., 0., 0.]] {
            return Err("invalid dual-lane mask admitted radiance".into());
        }
        let mut bad = wire;
        bad[48..52].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx.ClearUnorderedAccessViewFloat(
                r.bounce[0].uav.as_ref().unwrap(),
                &[7., 8., 9., 10.],
            );
            g.ctx.ClearUnorderedAccessViewFloat(
                r.skylight[0].uav.as_ref().unwrap(),
                &[11., 12., 13., 14.],
            );
            g.ctx.ClearUnorderedAccessViewFloat(
                r.diagnostic.uav.as_ref().unwrap(),
                &[15., 16., 17., 18.],
            );
        }
        if run(&bad, good())?
            != [
                [7., 8., 9., 10.],
                [11., 12., 13., 14.],
                [15., 16., 17., 18.],
            ]
        {
            return Err("diffuse wrong dimensions wrote native sentinels".into());
        }
        r.direct[0].upload(g, &[[f32::NAN, 1., 1., 1.]; 24])?;
        r.sky[0].upload(g, &[[1., 1., 1., 0.]; 24])?;
        let mut gather = f.gather_constants().map_err(|why| format!("{why:?}"))?;
        let do_gather = |wire: &[u8; diffuse::GATHER_BYTES], depth: &Tex| -> R<()> {
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.gather_cb, 0, None, wire.as_ptr().cast(), 0, 0);
            }
            dispatch(
                g,
                &r.gather,
                Some(&r.gather_cb),
                [
                    depth.read_view()?,
                    n.read_view()?,
                    r.direct[0].read_view()?,
                    r.albedo[0].read_view()?,
                    r.sky[0].read_view()?,
                ],
                [
                    r.fresh_bounce.write_view()?,
                    r.fresh_sky.write_view()?,
                    r.gather_diagnostic.write_view()?,
                ],
                e,
            );
            Ok(())
        };
        let neutral = || -> R<bool> {
            Ok(g.floats(&r.fresh_bounce)?
                .iter()
                .chain(&g.floats(&r.fresh_sky)?)
                .chain(&g.floats(&r.gather_diagnostic)?)
                .all(|&a| a == [0.; 4]))
        };
        do_gather(&gather, &depth)?;
        if !neutral()? {
            return Err("invalid direct or unauthorized sky produced actual light".into());
        }
        do_gather(&gather, &missing_depth)?;
        if !neutral()? {
            return Err("clear depth without authorized receiver produced light".into());
        }
        for (i, v) in [
            (0, f32::NAN.to_bits()),
            (4, 0f32.to_bits()),
            (5, 1f32.to_bits()),
            (6, (-1f32).to_bits()),
            (7, f32::NAN.to_bits()),
            (10, 7),
            (11, 3),
        ] {
            let mut bad = gather;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            unsafe {
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.fresh_bounce.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
            }
            do_gather(&bad, &depth)?;
            if !neutral()? {
                return Err("malformed diffuse gather wire produced light".into());
            }
        }
        gather[32..36].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx.ClearUnorderedAccessViewFloat(
                r.fresh_bounce.uav.as_ref().unwrap(),
                &[7., 8., 9., 10.],
            );
        }
        do_gather(&gather, &depth)?;
        if g.floats(&r.fresh_bounce)?
            .iter()
            .any(|&a| a != [7., 8., 9., 10.])
        {
            return Err("wrong diffuse extent overwrote sentinel".into());
        }
        let original = rgba()?;
        original.upload(g, &[[1., 2., 3., 0.5]; 24])?;
        let mut b1 = [[0.25, 0.5, 1., 2.]; 24];
        b1[0] = [1., 1., 1., 0.];
        b1[1] = [f32::NAN, 1., 1., 1.];
        r.bounce[0].upload(g, &b1)?;
        r.skylight[0].upload(g, &[[0.125, 0.25, 0.5, 1.]; 24])?;
        dispatch(
            g,
            &r.composite,
            None,
            [
                original.read_view()?,
                r.bounce[0].read_view()?,
                r.skylight[0].read_view()?,
            ],
            [r.output.write_view()?],
            e,
        );
        let color = g.floats(&r.output)?;
        if color[..2] != [[1.125, 2.25, 3.5, 0.5]; 2]
            || color[2..].iter().any(|&a| a != [1.375, 2.75, 4.5, 0.5])
        {
            return Err("diffuse malformed independent lane or alpha composition wrong".into());
        }
        // A genuine raw RGBA32F native texture stores signed-zero and smallest
        // positive subnormal bits. No arithmetic on inactive lanes may change them.
        let raw = [-0.0, f32::from_bits(1), 0.5, -0.0];
        original.upload(g, &[raw; 24])?;
        r.bounce[0].upload(g, &[[0.; 4]; 24])?;
        r.skylight[0].upload(g, &[[0.; 4]; 24])?;
        let compose = || -> R<Image> {
            dispatch(
                g,
                &r.composite,
                None,
                [
                    original.read_view()?,
                    r.bounce[0].read_view()?,
                    r.skylight[0].read_view()?,
                ],
                [r.output.write_view()?],
                e,
            );
            g.floats(&r.output)
        };
        let bits = raw.map(f32::to_bits);
        if g.floats(&original)?
            .iter()
            .any(|v| v.map(f32::to_bits) != bits)
            || compose()?.iter().any(|v| v.map(f32::to_bits) != bits)
        {
            return Err(
                "native no-contribution diffuse failed exact signed-zero/subnormal base bits"
                    .into(),
            );
        }
        r.bounce[0].upload(g, &[[f32::from_bits(1), 0., 0.25, 1.]; 24])?;
        let want = [-0.0, f32::from_bits(1), 0.75, -0.0f32].map(f32::to_bits);
        if compose()?.iter().any(|v| v.map(f32::to_bits) != want) {
            return Err("native inactive diffuse channels altered raw base bits".into());
        }
        let spoof = Tex {
            tex: r.fresh_bounce.tex.clone(),
            srv: r.fresh_sky.srv.clone(),
            uav: r.fresh_bounce.uav.clone(),
            rtv: None,
            dsv: None,
        };
        if spoof.evidence(g).is_ok() {
            return Err("diffuse admitted foreign native SRV".into());
        }
        Ok(())
    }
}
