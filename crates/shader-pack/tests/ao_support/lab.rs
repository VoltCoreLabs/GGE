//! Actual owned three-compute AO pipeline. No game inputs or shared-context state claim.
use super::{
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer::Loan,
};
use gge_shader_pack::{
    AoOwnedPack,
    ao::{self, Action, Frame, Inputs, Pass, Proven, Role, Work},
};
use windows::{Win32::Graphics::Direct3D11::*, core::IUnknown};

struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    reconstruct: ID3D11ComputeShader,
    temporal: ID3D11ComputeShader,
    composite: ID3D11ComputeShader,
    march_cb: ID3D11Buffer,
    resolve_cb: ID3D11Buffer,
    fresh: Tex,
    points: Tex,
    resolved: [Tex; 2],
    diagnostic: Tex,
    output: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, pack: &AoOwnedPack) -> R<Self> {
        let make = || Tex::new(g, f.extent, Kind::Compute, None);
        Ok(Self {
            extent: f.extent,
            generation: f.stamp.generation,
            reconstruct: g.cs(&pack.reconstruct)?,
            temporal: g.cs(&pack.temporal)?,
            composite: g.cs(&pack.composite)?,
            march_cb: g.buffer(ao::MARCH_BYTES as u32, D3D11_BIND_CONSTANT_BUFFER, None)?,
            resolve_cb: g.buffer(ao::RESOLVE_BYTES as u32, D3D11_BIND_CONSTANT_BUFFER, None)?,
            fresh: make()?,
            points: make()?,
            resolved: [make()?, make()?],
            diagnostic: Tex::new(g, f.extent, Kind::Output, None)?,
            output: Tex::new(g, f.extent, Kind::Output, None)?,
        })
    }
    fn qualify(&self, g: &Gpu, source: &Loan<'_>, slot: usize, history: bool) -> R<()> {
        let e = source.frame().extent;
        let v = |t: &Tex| t.evidence(g);
        let s = source.current();
        ao::validate_views(
            e,
            Pass::March,
            &[
                v(&s.depth)?,
                v(&s.normal)?,
                v(&self.fresh)?,
                v(&self.points)?,
            ],
        )
        .map_err(|e| format!("AO march view roles {e:?}"))?;
        if history {
            let (_, old) = source.previous().ok_or("actual prior scene unavailable")?;
            ao::validate_views(
                e,
                Pass::HistoryResolve,
                &[
                    v(&self.fresh)?,
                    v(&self.points)?,
                    v(&s.normal)?,
                    v(&s.motion)?,
                    v(&self.resolved[1 - slot])?,
                    v(&old.depth)?,
                    v(&old.normal)?,
                    v(&self.resolved[slot])?,
                    v(&self.diagnostic)?,
                ],
            )
            .map_err(|e| format!("AO history view roles {e:?}"))?;
        } else {
            ao::validate_views(
                e,
                Pass::FreshResolve,
                &[
                    v(&self.fresh)?,
                    v(&self.points)?,
                    v(&s.normal)?,
                    v(&self.resolved[slot])?,
                    v(&self.diagnostic)?,
                ],
            )
            .map_err(|e| format!("AO fresh view roles {e:?}"))?;
        }
        ao::validate_views(
            e,
            Pass::AmbientComposite,
            &[
                v(&s.original)?,
                v(&s.ambient)?,
                v(&self.resolved[slot])?,
                v(&self.output)?,
            ],
        )
        .map_err(|e| format!("AO composite view roles {e:?}"))?;
        Ok(())
    }
}
fn dispatch<const N: usize, const M: usize>(
    g: &Gpu,
    shader: &ID3D11ComputeShader,
    cb: Option<&ID3D11Buffer>,
    reads: [Option<ID3D11ShaderResourceView>; N],
    writes: [Option<ID3D11UnorderedAccessView>; M],
    extent: [u32; 2],
) {
    // SAFETY: explicitly owned serialized immediate context, actual role validation before any
    // dispatch, distinct native views. Each pass clears touched SRV/UAV/CB/shader bindings.
    let clear_reads: [Option<ID3D11ShaderResourceView>; N] = std::array::from_fn(|_| None);
    let clear_writes: [Option<ID3D11UnorderedAccessView>; M] = std::array::from_fn(|_| None);
    unsafe {
        g.ctx.CSSetShader(shader, None);
        g.ctx.CSSetConstantBuffers(0, Some(&[cb.cloned()]));
        g.ctx.CSSetShaderResources(0, Some(&reads));
        g.ctx
            .CSSetUnorderedAccessViews(0, M as u32, Some(writes.as_ptr()), None);
        g.ctx
            .Dispatch(extent[0].div_ceil(8), extent[1].div_ceil(8), 1);
        g.ctx
            .CSSetUnorderedAccessViews(0, M as u32, Some(clear_writes.as_ptr()), None);
        g.ctx.CSSetShaderResources(0, Some(&clear_reads));
        g.ctx.CSSetConstantBuffers(0, Some(&[None]));
        g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
pub(super) struct Receipt {
    pub texture: ID3D11Texture2D,
    pub work: Option<Work>,
    slot: usize,
}
#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub fresh: Image,
    pub points: Image,
    pub resolved: Image,
    pub diagnostic: Image,
    pub composite: Image,
}
struct CommittedGeometry {
    frame: Frame,
    // These canonical COM references keep the exact predecessor resources alive while
    // AO history remains admissible; a recycled address cannot confer provenance.
    depth: IUnknown,
    normal: IUnknown,
}
impl CommittedGeometry {
    fn pin(frame: Frame, slot: &super::producer::Slot) -> R<Self> {
        Ok(Self {
            frame,
            depth: id(&slot.depth.tex)?,
            normal: id(&slot.normal.tex)?,
        })
    }
    fn matches(&self, frame: Frame, slot: &super::producer::Slot) -> R<bool> {
        Ok(self.frame == frame
            && self.depth == id(&slot.depth.tex)?
            && self.normal == id(&slot.normal.tex)?)
    }
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a AoOwnedPack,
    resources: Option<Resources>,
    previous: Option<CommittedGeometry>,
    last_attempt: Option<Frame>,
    last_slot: usize,
    dispatches: u64,
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: &'a AoOwnedPack) -> Self {
        Self {
            g,
            pack,
            resources: None,
            previous: None,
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
    pub fn render(&mut self, enabled: bool, source: &Loan<'_>, motion_enabled: bool) -> R<Receipt> {
        let f = source.frame();
        if self.last_attempt.is_some_and(|p| {
            f.stamp.submission <= p.stamp.submission
                || f.stamp.generation < p.stamp.generation
                || f.stamp.generation == p.stamp.generation
                    && (f.stamp.frame < p.stamp.frame
                        || f.clock_ns < p.clock_ns
                        || f.stamp.frame == p.stamp.frame && f.clock_ns != p.clock_ns)
        }) {
            return Err("stale AO callback before any mutation".into());
        }
        self.last_attempt = Some(f);
        let previous = self.previous.take();
        let original = || Receipt {
            texture: source.current().original.tex.clone(),
            work: None,
            slot: self.last_slot,
        };
        if !enabled {
            return Ok(original());
        }
        f.validate()
            .map_err(|e| format!("AO active settings {e:?}"))?;
        if f.settings.strength == 0. {
            return Ok(original());
        }
        let g = self.g;
        let s = source.current();
        let proof = |t: &Tex, role: Role| {
            t.evidence(g).map(|view| Proven {
                stamp: f.stamp,
                role,
                view,
            })
        };
        // Equal metadata is not actual predecessor ownership. Check live canonical D32
        // and normal backing from the private producer's exact previous submission.
        let matching_native = match (previous.as_ref(), source.previous()) {
            (Some(committed), Some((frame, slot))) => committed.matches(frame, slot)?,
            _ => false,
        };
        let motion = if motion_enabled && matching_native {
            Some(proof(&s.motion, Role::PreviousUvMotionStatus)?)
        } else {
            None
        };
        let inputs = Inputs {
            original: proof(&s.original, Role::OriginalLinear)?,
            ambient: proof(&s.ambient, Role::OwnedDiffuseAmbient)?,
            depth: proof(&s.depth, Role::NativeDepthLess)?,
            normal: proof(&s.normal, Role::WorldNormalValid)?,
            motion,
        };
        let action = ao::select(true, f, Some(inputs), previous.as_ref().map(|p| p.frame))
            .map_err(|e| format!("AO refused input {e:?}"))?;
        let Action::Active(work) = action else {
            return Ok(original());
        };
        if self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != f.extent || r.generation != f.stamp.generation)
        {
            self.resources = Some(Resources::new(g, f, self.pack)?);
        }
        let r = self.resources.as_ref().ok_or("no optional AO resources")?;
        let slot = 1 - self.last_slot;
        r.qualify(g, source, slot, work.previous().is_some())?;
        let committed = CommittedGeometry::pin(f, s)?;
        let march_wire = f
            .march_constants()
            .map_err(|e| format!("AO march constants {e:?}"))?;
        let resolve_wire = work.resolve_constants();
        let march_reads = [s.depth.read_view()?, s.normal.read_view()?];
        let march_writes = [r.fresh.write_view()?, r.points.write_view()?];
        let (motion, old_ao, old_depth, old_normal) = if work.previous().is_some() {
            let (_, old) = source.previous().ok_or("no matching previous geometry")?;
            (
                s.motion.read_view()?,
                r.resolved[1 - slot].read_view()?,
                old.depth.read_view()?,
                old.normal.read_view()?,
            )
        } else {
            (None, None, None, None)
        };
        let resolve_reads = [
            r.fresh.read_view()?,
            r.points.read_view()?,
            s.normal.read_view()?,
            motion,
            old_ao,
            old_depth,
            old_normal,
        ];
        let resolve_writes = [r.resolved[slot].write_view()?, r.diagnostic.write_view()?];
        let comp_reads = [
            s.original.read_view()?,
            s.ambient.read_view()?,
            r.resolved[slot].read_view()?,
        ];
        let comp_writes = [r.output.write_view()?];
        // SAFETY: exact checked fixed-size constants, live private buffers; no CPU feedback.
        unsafe {
            g.ctx
                .UpdateSubresource(&r.march_cb, 0, None, march_wire.as_ptr().cast(), 0, 0);
            g.ctx
                .UpdateSubresource(&r.resolve_cb, 0, None, resolve_wire.as_ptr().cast(), 0, 0);
        }
        dispatch(
            g,
            &r.reconstruct,
            Some(&r.march_cb),
            march_reads,
            march_writes,
            f.extent,
        );
        dispatch(
            g,
            &r.temporal,
            Some(&r.resolve_cb),
            resolve_reads,
            resolve_writes,
            f.extent,
        );
        dispatch(g, &r.composite, None, comp_reads, comp_writes, f.extent);
        g.device_ok()?;
        self.dispatches = self
            .dispatches
            .checked_add(3)
            .ok_or("AO dispatch counter overflow")?;
        self.last_slot = slot;
        self.previous = Some(committed);
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(work),
            slot,
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let work = receipt.work.ok_or("no AO evidence on bypass")?;
        let r = self.resources.as_ref().ok_or("no AO resources")?;
        if self
            .previous
            .as_ref()
            .is_none_or(|p| p.frame != work.current())
            || receipt.slot != self.last_slot
            || id(&receipt.texture)? != id(&r.output.tex)?
        {
            return Err("stale AO diagnostic receipt cannot label overwritten scratch".into());
        }
        Ok(Observed {
            fresh: self.g.floats(&r.fresh)?,
            points: self.g.floats(&r.points)?,
            resolved: self.g.floats(&r.resolved[receipt.slot])?,
            diagnostic: self.g.floats(&r.diagnostic)?,
            composite: self.g.floats(&r.output)?,
        })
    }
    pub fn original_exact(&self, r: &Receipt, source: &Loan<'_>) -> R<bool> {
        Ok(r.work.is_none() && id(&r.texture)? == id(&source.current().original.tex)?)
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self.resources.as_ref().ok_or("no retained AO scratch")?;
        unsafe {
            self.g.ctx.ClearUnorderedAccessViewFloat(
                r.output.uav.as_ref().ok_or("no AO output UAV")?,
                &[17., 18., 19., 0.25],
            );
        }
        Ok(())
    }
    pub fn retained_sentinel(&self) -> R<bool> {
        let r = self.resources.as_ref().ok_or("no retained AO scratch")?;
        Ok(self
            .g
            .floats(&r.output)?
            .iter()
            .all(|&p| p == [17., 18., 19., 0.25]))
    }
    /// Genuine native hostile-wire defense in an independent small scratch set (NOT a real
    /// successful owned AO frame). Invalid device depth/normal/b0 become neutral, dimension
    /// mismatch writes nothing; direct ambient composition cannot occlude unknown contribution.
    pub fn defence(&self, f: Frame) -> R<()> {
        let g = self.g;
        let mut f = f;
        f.extent = [8, 3];
        let r = Resources::new(g, f, self.pack)?;
        let mut depths = [0.94f32; 24];
        depths[0] = 1.;
        depths[1] = f32::NAN;
        depths[2] = -0.1;
        depths[3] = 1.01;
        let depth_bytes: Vec<_> = depths.iter().flat_map(|x| x.to_le_bytes()).collect();
        let depth = Tex::new(g, f.extent, Kind::Depth, Some(&depth_bytes))?;
        let mut normals = [[0., 0., -1., 1.]; 24];
        normals[4] = [0., 0., 0., 0.];
        normals[5] = [0., 0., -0.8, 1.];
        let n = Tex::new(g, f.extent, Kind::Input, None)?;
        n.upload(g, &normals)?;
        let valid = f
            .march_constants()
            .map_err(|e| format!("AO direct wire {e:?}"))?;
        let run = |wire: &[u8; ao::MARCH_BYTES]| -> R<Image> {
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.march_cb, 0, None, wire.as_ptr().cast(), 0, 0);
            }
            dispatch(
                g,
                &r.reconstruct,
                Some(&r.march_cb),
                [depth.read_view()?, n.read_view()?],
                [r.fresh.write_view()?, r.points.write_view()?],
                f.extent,
            );
            g.floats(&r.fresh)
        };
        let now = run(&valid)?;
        if now[..6].iter().any(|&p| p != [1., 0., 0., 0.]) || now[6..].iter().all(|p| p[2] == 0.) {
            return Err("invalid native depth or normals were reconstructed".into());
        }
        for (index, value) in [
            (0, f32::NAN.to_bits()),
            (4, 0f32.to_bits()),
            (7, 1f32.to_bits()),
            (10, 7),
        ] {
            let mut bad = valid;
            bad[index * 4..(index + 1) * 4].copy_from_slice(&value.to_le_bytes());
            if run(&bad)?.iter().any(|&a| a != [1., 0., 0., 0.]) {
                return Err("malformed AO b0 produced nonneutral visibility".into());
            }
        }
        let mut bad = valid;
        bad[32..36].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx
                .ClearUnorderedAccessViewFloat(r.fresh.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
        }
        if run(&bad)?.iter().any(|&a| a != [7., 8., 9., 10.]) {
            return Err("AO wrong dimensions wrote sentinel".into());
        }
        // A genuine independent resolve fixture uses dyadic projection/depth and a
        // translated UV witness exactly at the accepted 1/8-pixel consistency boundary.
        // This is direct defensive shader work, not an accepted native Lab frame.
        let prior_depth_value = 0.75f32;
        let p = ao::Projection {
            near: 1.,
            far: 4.,
            tan_half_fov: [1., 1.],
        };
        let old_depth_bytes: Vec<_> = (0..24)
            .flat_map(|_| prior_depth_value.to_le_bytes())
            .collect();
        let old_depth = Tex::new(g, f.extent, Kind::Depth, Some(&old_depth_bytes))?;
        let sky_depth_bytes: Vec<_> = (0..24).flat_map(|_| 1f32.to_le_bytes()).collect();
        let old_sky = Tex::new(g, f.extent, Kind::Depth, Some(&sky_depth_bytes))?;
        let other_depth_bytes: Vec<_> = (0..24).flat_map(|_| 0.25f32.to_le_bytes()).collect();
        let old_far = Tex::new(g, f.extent, Kind::Depth, Some(&other_depth_bytes))?;
        let old_normals = Tex::new(g, f.extent, Kind::Input, None)?;
        let motion = Tex::new(g, f.extent, Kind::Input, None)?;
        let prior_ao = Tex::new(g, f.extent, Kind::Input, None)?;
        let mut points = [[0.; 4]; 24];
        let mut factors = [[0.75, 8., 1., 0.]; 24];
        let pivot = 11;
        factors[pivot - 1][0] = 0.5;
        for (i, dst) in points.iter_mut().enumerate() {
            let xyz = ao::reconstruct(
                p,
                f.extent,
                [(i % 8) as u32, (i / 8) as u32],
                prior_depth_value,
            )
            .map_err(|e| format!("AO fixture reconstruction {e:?}"))?
            .ok_or("AO fixture point")?;
            *dst = [xyz[0] as f32, xyz[1] as f32, xyz[2] as f32, 1.];
        }
        let good_normal = [0., 0., -1., 1.];
        let good_ao = [0.625, 8., 1., 0.];
        let good_motion = [0., 0., 1., 4.];
        n.upload(g, &[good_normal; 24])?;
        r.points.upload(g, &points)?;
        r.fresh.upload(g, &factors)?;
        let mut resolve_wire = [0u8; ao::RESOLVE_BYTES];
        for (index, word) in [
            1f32.to_bits(),
            4f32.to_bits(),
            1f32.to_bits(),
            1f32.to_bits(),
            0,
            0,
            0,
            0.75f32.to_bits(),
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
            resolve_wire[index * 4..(index + 1) * 4].copy_from_slice(&word.to_le_bytes());
        }
        let resolve = |wire: &[u8; ao::RESOLVE_BYTES],
                       prior_depth: &Tex,
                       prior_normal: [f32; 4],
                       old: [f32; 4],
                       m: [f32; 4]|
         -> R<([f32; 4], [f32; 4])> {
            old_normals.upload(g, &[prior_normal; 24])?;
            prior_ao.upload(g, &[old; 24])?;
            motion.upload(g, &[m; 24])?;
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
                    r.points.read_view()?,
                    n.read_view()?,
                    motion.read_view()?,
                    prior_ao.read_view()?,
                    prior_depth.read_view()?,
                    old_normals.read_view()?,
                ],
                [r.resolved[0].write_view()?, r.diagnostic.write_view()?],
                f.extent,
            );
            Ok((
                g.floats(&r.resolved[0])?[pivot],
                g.floats(&r.diagnostic)?[pivot],
            ))
        };
        let accepted = ([0.65625, 8., 1., 0.], [0.75, 3., 1., 4.]);
        // At exactly 0.125 physical pixel, nearest discrete pixel is still (3,1).
        if resolve(&resolve_wire, &old_depth, good_normal, good_ao, good_motion)? != accepted
            || resolve(
                &resolve_wire,
                &old_depth,
                good_normal,
                good_ao,
                [0.015625, 0., 1., 4.],
            )? != accepted
        {
            return Err(
                "actual direct AO history failed known positive/consistency boundary".into(),
            );
        }
        for (d, pn, a, m, expected_reason) in [
            (&old_depth, good_normal, good_ao, [0., 0., 0., 3.], 1.),
            (&old_depth, good_normal, good_ao, [0.0157, 0., 1., 4.], 2.),
            (&old_sky, good_normal, good_ao, good_motion, 3.),
            (&old_far, good_normal, good_ao, good_motion, 3.),
            (&old_depth, [0., 1., 0., 1.], good_ao, good_motion, 3.),
            (
                &old_depth,
                good_normal,
                [0.625, 8.5, 1., 0.],
                good_motion,
                3.,
            ),
            (
                &old_depth,
                good_normal,
                [f32::NAN, 8., 1., 0.],
                good_motion,
                3.,
            ),
            (
                &old_depth,
                good_normal,
                [0.375, 8., 1., 0.],
                good_motion,
                3.,
            ),
        ] {
            let (a, diagnostic) = resolve(&resolve_wire, d, pn, a, m)?;
            if a != factors[pivot] || diagnostic != [0., -1., -1., expected_reason] {
                return Err(format!("actual direct AO prior rejection expected reason {expected_reason}, got {diagnostic:?}").into());
            }
        }
        // Positive-conditioned binary32 finite guard: every lane of old, fresh,
        // and neighborhood AO may be nonfinite in the actual typed texture.
        // Keep the valid control (real blended history) before and after the
        // hostile inputs; no dependence on compiler float-comparison shortcuts.
        let nonfinite_bits = [
            0x7f800000, 0xff800000, // +/- infinity
            0x7fc00000, 0xffc00000, // +/- quiet NaN
            0x7f800001, 0xff800001, // +/- signaling NaN payload
        ];
        for lane in 0..4 {
            for bits in nonfinite_bits {
                let mut old = good_ao;
                old[lane] = f32::from_bits(bits);
                if resolve(&resolve_wire, &old_depth, good_normal, old, good_motion)?
                    != (factors[pivot], [0., -1., -1., 3.])
                {
                    return Err(
                        format!("nonfinite old AO lane {lane} raw {bits:08x} admitted").into(),
                    );
                }
                let mut current = factors;
                current[pivot][lane] = f32::from_bits(bits);
                r.fresh.upload(g, &current)?;
                if resolve(&resolve_wire, &old_depth, good_normal, good_ao, good_motion)?
                    != ([1., 0., 0., 0.], [0., -1., -1., 1.])
                {
                    return Err(format!(
                        "nonfinite current AO lane {lane} raw {bits:08x} admitted"
                    )
                    .into());
                }
                current = factors;
                current[pivot - 1][lane] = f32::from_bits(bits);
                r.fresh.upload(g, &current)?;
                if resolve(&resolve_wire, &old_depth, good_normal, good_ao, good_motion)?
                    != (factors[pivot], accepted.1)
                {
                    return Err(format!(
                        "nonfinite neighbor AO lane {lane} raw {bits:08x} changed clamp"
                    )
                    .into());
                }
                r.fresh.upload(g, &factors)?;
            }
        }
        // Legal finite lane values, including signed zero, retain the exact
        // range/integer/sentinel gate and the same positive admitted history.
        if resolve(
            &resolve_wire,
            &old_depth,
            good_normal,
            [0.625, 8., 1., -0.],
            good_motion,
        )? != accepted
            || resolve(&resolve_wire, &old_depth, good_normal, good_ao, good_motion)? != accepted
        {
            return Err("finite AO guard changed positive history".into());
        }
        for (index, value) in [
            (0, f32::NAN.to_bits()),
            (7, 1f32.to_bits()),
            (10, f32::NAN.to_bits()),
            (11, 1f32.to_bits()),
            (14, 2),
            (15, 1),
        ] {
            let mut bad = resolve_wire;
            bad[index * 4..(index + 1) * 4].copy_from_slice(&value.to_le_bytes());
            if resolve(&bad, &old_depth, good_normal, good_ao, good_motion)?
                != (factors[pivot], [0., -1., -1., 0.])
            {
                return Err("malformed history wire admitted old AO".into());
            }
        }
        let mut wrong_extent = resolve_wire;
        wrong_extent[48..52].copy_from_slice(&9u32.to_le_bytes());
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
        if resolve(&wrong_extent, &old_depth, good_normal, good_ao, good_motion)?
            != ([7., 8., 9., 10.], [11., 12., 13., 14.])
        {
            return Err("wrong AO history dimensions wrote diagnostic/sentinel".into());
        }
        // Verify actual backing, not merely metadata supplied by our typed wrapper.
        let foreign = Tex {
            tex: r.fresh.tex.clone(),
            srv: r.points.srv.clone(),
            uav: r.fresh.uav.clone(),
            rtv: None,
            dsv: None,
        };
        if foreign.evidence(g).is_ok() {
            return Err("native foreign AO SRV/backing admitted".into());
        }
        // Actual native composite: valid independent ambient, then unknown/invalid decomposition.
        let source = Tex::new(g, f.extent, Kind::Input, None)?;
        let ambient = Tex::new(g, f.extent, Kind::Input, None)?;
        source.upload(g, &[[10., 4., 1., 0.5]; 24])?;
        ambient.upload(g, &[[2., 1., 0.25, 0.]; 24])?;
        let mut ao_layer = [[0.5, 8., 1., 0.]; 24];
        ao_layer[0] = [1., 0., 0., 0.];
        ao_layer[1][0] = f32::NAN;
        r.resolved[0].upload(g, &ao_layer)?;
        dispatch(
            g,
            &r.composite,
            None,
            [
                source.read_view()?,
                ambient.read_view()?,
                r.resolved[0].read_view()?,
            ],
            [r.output.write_view()?],
            f.extent,
        );
        let got = g.floats(&r.output)?;
        if got[..2] != [[10., 4., 1., 0.5]; 2]
            || got[2..].iter().any(|&v| v != [9., 3.5, 0.875, 0.5])
        {
            return Err("actual AO ambient-only/direct/alpha defense failed".into());
        }
        // Every nonfinite lane must also keep the exact original ambient
        // composite, even when all other lanes are valid and would darken it.
        let mut bad_layers = [[0.5, 8., 1., 0.]; 24];
        for lane in 0..4 {
            for (j, bits) in nonfinite_bits.into_iter().enumerate() {
                bad_layers[lane * nonfinite_bits.len() + j][lane] = f32::from_bits(bits);
            }
        }
        r.resolved[0].upload(g, &bad_layers)?;
        dispatch(
            g,
            &r.composite,
            None,
            [
                source.read_view()?,
                ambient.read_view()?,
                r.resolved[0].read_view()?,
            ],
            [r.output.write_view()?],
            f.extent,
        );
        if g.floats(&r.output)?
            .iter()
            .any(|&v| v != [10., 4., 1., 0.5])
        {
            return Err("nonfinite AO lane darkened actual composite".into());
        }
        r.resolved[0].upload(g, &ao_layer)?;
        ambient.upload(g, &[[11., 0., 0., 0.]; 24])?;
        dispatch(
            g,
            &r.composite,
            None,
            [
                source.read_view()?,
                ambient.read_view()?,
                r.resolved[0].read_view()?,
            ],
            [r.output.write_view()?],
            f.extent,
        );
        if g.floats(&r.output)?
            .iter()
            .any(|&v| v != [10., 4., 1., 0.5])
        {
            return Err("unknown ambient decomposition darkened source".into());
        }
        Ok(())
    }
}
