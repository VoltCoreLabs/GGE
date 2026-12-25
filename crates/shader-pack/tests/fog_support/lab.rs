//! Private actual native source provider with authoritative owner token, and transactional
//! fog planner commit only after successful native submission. No external game input.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer,
};
use gge_shader_pack::{
    FogOwnedPack, SurfaceMotionPack,
    fog::{self, Action, Frame, Inputs, Planner, Proven, Role, Work},
};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::*;
/// Source-side explicit owned chart; not optional effect scratch. A private Rc
/// token binds the fog timeline to this actual provider, even across a
/// multi-second interval where previous image-motion is correctly unavailable.
pub(super) struct Provider<'a> {
    g: &'a Gpu,
    producer: producer::Producer<'a>,
    owner: Rc<()>,
}
pub(super) struct Source<'a> {
    owner: Rc<()>,
    geometry: producer::Loan<'a>,
    original: Tex,
    front: Tex,
    front_depth: Tex,
    mask: Tex,
}
#[derive(Debug, PartialEq)]
pub(super) struct SourceObserved {
    pub original: Image,
    pub front: Image,
    pub front_depth: Vec<f32>,
    pub mask: Image,
}
impl<'a> Provider<'a> {
    pub fn new(g: &'a Gpu, pack: &SurfaceMotionPack) -> R<Self> {
        Ok(Self {
            g,
            producer: producer::Producer::new(g, pack)?,
            owner: Rc::new(()),
        })
    }
    pub fn draw(&mut self, f: gge_shader_pack::ao::Frame) -> R<()> {
        self.producer.draw(f)
    }
    pub fn loan(&self) -> R<Source<'_>> {
        let geometry = self.producer.loan()?;
        let f = geometry.frame();
        let chart = chart::chart(f);
        let source = || Tex::new(self.g, f.extent, Kind::Input, None);
        let original = source()?;
        let front = source()?;
        let bytes: Vec<_> = chart
            .front_depth
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let front_depth = Tex::new(self.g, f.extent, Kind::Depth, Some(&bytes))?;
        let mask = source()?;
        original.upload(self.g, &chart.original)?;
        front.upload(self.g, &chart.front)?;
        mask.upload(self.g, &chart.mask)?;
        Ok(Source {
            owner: Rc::clone(&self.owner),
            geometry,
            original,
            front,
            front_depth,
            mask,
        })
    }
    pub fn observe(&self) -> R<producer::Observed> {
        self.producer.observe()
    }
}
impl Source<'_> {
    /// Deliberate native fixture fault: same actual owner/geometry loan but a
    /// canonical SRV from another actual texture. Never a real accepted source.
    pub fn spoof_front_for_fixture(&mut self) {
        self.front.srv = self.mask.srv.clone();
    }
    pub fn has_image_predecessor(&self) -> bool {
        self.geometry.previous().is_some()
    }
    pub fn base(&self) -> &Tex {
        &self.original
    }
    fn background(&self) -> &Tex {
        &self.geometry.current().original
    }
    pub fn observe(&self, g: &Gpu) -> R<SourceObserved> {
        Ok(SourceObserved {
            original: g.floats(&self.original)?,
            front: g.floats(&self.front)?,
            front_depth: g.depth(&self.front_depth)?,
            mask: g.floats(&self.mask)?,
        })
    }
    fn inputs(&self, g: &Gpu) -> R<Inputs> {
        let stamp = self.geometry.frame().stamp;
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        Ok(Inputs {
            original: p(self.base(), Role::Original)?,
            background: p(self.background(), Role::Background)?,
            back_depth: p(&self.geometry.current().depth, Role::BackDepth)?,
            front: p(&self.front, Role::Front)?,
            front_depth: p(&self.front_depth, Role::FrontDepth)?,
            mask: p(&self.mask, Role::Mask)?,
        })
    }
}
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    shader: ID3D11ComputeShader,
    cb: ID3D11Buffer,
    output: Tex,
    optical: Tex,
    diagnostic: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, pack: &FogOwnedPack) -> R<Self> {
        let e = f.weather.geometry.extent;
        Ok(Self {
            extent: e,
            generation: f.weather.geometry.stamp.generation,
            shader: g.cs(&pack.volume)?,
            cb: g.buffer(fog::CONSTANT_BYTES as u32, D3D11_BIND_CONSTANT_BUFFER, None)?,
            output: Tex::new(g, e, Kind::Output, None)?,
            optical: Tex::new(g, e, Kind::Output, None)?,
            diagnostic: Tex::new(g, e, Kind::Output, None)?,
        })
    }
}
pub(super) struct Receipt {
    texture: ID3D11Texture2D,
    work: Option<Work>,
}
impl Receipt {
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }
    pub const fn work(&self) -> Option<Work> {
        self.work
    }
}
#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub color: Image,
    pub optical: Image,
    pub diagnostic: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a FogOwnedPack,
    resources: Option<Resources>,
    owner: Option<Rc<()>>,
    planner: Planner,
    dispatches: u64,
}
fn dispatch(
    g: &Gpu,
    shader: &ID3D11ComputeShader,
    cb: &ID3D11Buffer,
    reads: [Option<ID3D11ShaderResourceView>; 6],
    writes: [Option<ID3D11UnorderedAccessView>; 3],
    e: [u32; 2],
) {
    // SAFETY: private serialized owned context, verified exact view roles, clear all touched slots.
    unsafe {
        g.ctx.CSSetShader(shader, None);
        g.ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
        g.ctx.CSSetShaderResources(0, Some(&reads));
        g.ctx
            .CSSetUnorderedAccessViews(0, 3, Some(writes.as_ptr()), None);
        g.ctx.Dispatch(e[0].div_ceil(8), e[1].div_ceil(8), 1);
        let none = [None, None, None];
        g.ctx
            .CSSetUnorderedAccessViews(0, 3, Some(none.as_ptr()), None);
        g.ctx
            .CSSetShaderResources(0, Some(&[None, None, None, None, None, None]));
        g.ctx.CSSetConstantBuffers(0, Some(&[None]));
        g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: &'a FogOwnedPack) -> Self {
        Self {
            g,
            pack,
            resources: None,
            owner: None,
            planner: Planner::default(),
            dispatches: 0,
        }
    }
    pub fn count(&self) -> u64 {
        self.dispatches
    }
    pub fn allocated(&self) -> bool {
        self.resources.is_some()
    }
    pub fn owner_bound(&self) -> bool {
        self.owner.is_some()
    }
    pub fn render(&mut self, enabled: bool, f: Frame, source: &Source<'_>) -> R<Receipt> {
        if f.weather.geometry != source.geometry.frame() {
            return Err("retagged fog geometry loan".into());
        }
        if self
            .owner
            .as_ref()
            .is_some_and(|p| !Rc::ptr_eq(p, &source.owner))
        {
            return Err("foreign fog source owner".into());
        }
        let g = self.g;
        let base = source.base();
        // OFF is still an actual owned native original, not a way to receive or
        // pin a texture created by another D3D11 device. Read-only evidence before
        // owner adoption/attempt mutation; no optional shader or scratch work.
        let qualified = (|| -> R<Option<Inputs>> {
            let base_view = base.evidence(g)?;
            if base_view.format != gge_shader_pack::ao::Format::Float4
                || base_view.extent != f.weather.geometry.extent
                || base_view.samples != 1
                || base_view.mip != 0
                || base_view.slice != 0
            {
                return Err("invalid actual fog original view before owner admission".into());
            }
            Ok(if enabled {
                Some(source.inputs(g)?)
            } else {
                None
            })
        })();
        let proofs = match qualified {
            Ok(p) => p,
            Err(e) => {
                // Established same owner and exact frame only: consume a genuinely newer
                // failed attempt and invalidate previous interpolation/receipt. The
                // planner refuses stale attempts without mutation. A cold invalid
                // provider, foreign owner or retagged loan never acquires the timeline.
                if self.owner.is_some() {
                    let _ = self.planner.plan(false, f, None);
                }
                return Err(e);
            }
        };
        if self.owner.is_none() {
            self.owner = Some(Rc::clone(&source.owner));
        }
        let action = self
            .planner
            .plan(enabled, f, proofs)
            .map_err(|why| format!("fog planner {why:?}"))?;
        let Action::Apply(w) = action else {
            return Ok(Receipt {
                texture: base.tex.clone(),
                work: None,
            });
        };
        let e = f.weather.geometry.extent;
        if self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != e || r.generation != f.weather.geometry.stamp.generation)
        {
            self.resources = Some(Resources::new(g, f, self.pack)?);
        }
        let r = self.resources.as_ref().ok_or("no owned fog resources")?;
        let depth = &source.geometry.current().depth;
        let v = |t: &Tex| t.evidence(g);
        fog::validate_views(
            e,
            &[
                v(base)?,
                v(source.background())?,
                v(depth)?,
                v(&source.front)?,
                v(&source.front_depth)?,
                v(&source.mask)?,
                v(&r.output)?,
                v(&r.optical)?,
                v(&r.diagnostic)?,
            ],
        )
        .map_err(|why| format!("fog actual native binding roles {why:?}"))?;
        let wire = w.constants();
        let reads = [
            base.read_view()?,
            source.background().read_view()?,
            depth.read_view()?,
            source.front.read_view()?,
            source.front_depth.read_view()?,
            source.mask.read_view()?,
        ];
        let writes = [
            r.output.write_view()?,
            r.optical.write_view()?,
            r.diagnostic.write_view()?,
        ];
        // SAFETY: exact checked b0 byte length, live private buffer.
        unsafe {
            g.ctx
                .UpdateSubresource(&r.cb, 0, None, wire.as_ptr().cast(), 0, 0);
        }
        dispatch(g, &r.shader, &r.cb, reads, writes, e);
        g.device_ok()?;
        self.dispatches = self
            .dispatches
            .checked_add(1)
            .ok_or("fog dispatch counter overflow")?;
        self.planner
            .commit(w)
            .map_err(|why| format!("fog commit {why:?}"))?;
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(w),
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let work = receipt.work.ok_or("no fog observation for bypass")?;
        let r = self.resources.as_ref().ok_or("fog output unavailable")?;
        if self.planner.committed() != Some(work) || id(&receipt.texture)? != id(&r.output.tex)? {
            return Err("stale fog observation cannot label overwritten scratch".into());
        }
        Ok(Observed {
            color: self.g.floats(&r.output)?,
            optical: self.g.floats(&r.optical)?,
            diagnostic: self.g.floats(&r.diagnostic)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self.resources.as_ref().ok_or("no retained fog output")?;
        for t in [&r.output, &r.optical, &r.diagnostic] {
            unsafe {
                self.g.ctx.ClearUnorderedAccessViewFloat(
                    t.uav.as_ref().ok_or("no fog UAV")?,
                    &[17., 18., 19., 0.25],
                );
            }
        }
        Ok(())
    }
    pub fn sentinel_retained(&self) -> R<bool> {
        let r = self.resources.as_ref().ok_or("no retained fog output")?;
        for t in [&r.output, &r.optical, &r.diagnostic] {
            if !self
                .g
                .floats(t)?
                .iter()
                .all(|&v| v == [17., 18., 19., 0.25])
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// Actual native differential shader probes, separate scratch, no accepted
    /// owner timeline or receipt. Positive baseline before each malformed set.
    pub fn defence(&self, mut f: Frame) -> R<()> {
        use gge_shader_pack::fog::Pixel;
        let g = self.g;
        f.weather.geometry.extent = [8, 3];
        f.settings.base_height = 1024.;
        f.light.direct = [0.; 3];
        f.weather.target = Some(gge_shader_pack::weather_light::Weather::Fog);
        let e = f.weather.geometry.extent;
        let r = Resources::new(g, f, self.pack)?;
        let rgba = || Tex::new(g, e, Kind::Input, None);
        let original = rgba()?;
        let background = rgba()?;
        let front = rgba()?;
        let mask = rgba()?;
        let depth = |values: &[f32]| -> R<Tex> {
            let bytes: Vec<_> = values.iter().flat_map(|x| x.to_le_bytes()).collect();
            Tex::new(g, e, Kind::Depth, Some(&bytes))
        };
        let encode = |z: f64| -> f32 {
            let p = f.weather.geometry.projection;
            let n = f64::from(p.near);
            let far = f64::from(p.far);
            (far / (far - n) * (1. - n / z)) as f32
        };
        let base = [1., 2., 3., 0.5];
        let bases = [base; 24];
        let mut fs = [[0.25, 0.5, 1., 0.25]; 24];
        let mut masks = [[1., 1., 1., 0.]; 24];
        let mut bds = [encode(6.); 24];
        let mut fds = [encode(2.1); 24];
        for i in 0..24 {
            if i >= 16 {
                bds[i] = 1.;
                masks[i][0] = 2.;
            }
            if i % 4 == 0 {
                fs[i] = [0.; 4];
                fds[i] = 1.;
                masks[i][1] = 0.;
            } else if i % 4 == 2 {
                fs[i][3] = 0.;
            } else if i % 4 == 3 {
                fs[i][3] = 1.;
            }
        }
        let originals: Vec<_> = (0..24)
            .map(|i| fog::compose_original(base, fs[i], masks[i][1] == 1.).unwrap())
            .collect();
        original.upload(g, &originals)?;
        background.upload(g, &bases)?;
        front.upload(g, &fs)?;
        mask.upload(g, &masks)?;
        let back_depth = depth(&bds)?;
        let front_depth = depth(&fds)?;
        let stamp = f.weather.geometry.stamp;
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        let inputs = Inputs {
            original: p(&original, Role::Original)?,
            background: p(&background, Role::Background)?,
            back_depth: p(&back_depth, Role::BackDepth)?,
            front: p(&front, Role::Front)?,
            front_depth: p(&front_depth, Role::FrontDepth)?,
            mask: p(&mask, Role::Mask)?,
        };
        let Action::Apply(w) = Planner::default()
            .plan(true, f, Some(inputs))
            .map_err(|why| format!("{why:?}"))?
        else {
            return Err("direct positive work not admitted".into());
        };
        let wire = w.constants();
        fog::validate_views(
            e,
            &[
                original.evidence(g)?,
                background.evidence(g)?,
                back_depth.evidence(g)?,
                front.evidence(g)?,
                front_depth.evidence(g)?,
                mask.evidence(g)?,
                r.output.evidence(g)?,
                r.optical.evidence(g)?,
                r.diagnostic.evidence(g)?,
            ],
        )
        .map_err(|why| format!("{why:?}"))?;
        let run = |wire: &[u8; fog::CONSTANT_BYTES], bd: &Tex, fd: &Tex| -> R<Observed> {
            // SAFETY: private exact b0 and outputs, deliberate malformed arguments
            // only in direct tests; dimension and per-pixel shader guards exercised.
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.cb, 0, None, wire.as_ptr().cast(), 0, 0);
                for t in [&r.output, &r.optical, &r.diagnostic] {
                    g.ctx
                        .ClearUnorderedAccessViewFloat(t.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
                }
            }
            dispatch(
                g,
                &r.shader,
                &r.cb,
                [
                    original.read_view()?,
                    background.read_view()?,
                    bd.read_view()?,
                    front.read_view()?,
                    fd.read_view()?,
                    mask.read_view()?,
                ],
                [
                    r.output.write_view()?,
                    r.optical.write_view()?,
                    r.diagnostic.write_view()?,
                ],
                e,
            );
            g.device_ok()?;
            Ok(Observed {
                color: g.floats(&r.output)?,
                optical: g.floats(&r.optical)?,
                diagnostic: g.floats(&r.diagnostic)?,
            })
        };
        let positive = run(&wire, &back_depth, &front_depth)?;
        let sigma = f64::from(w.sigma());
        let mut split = 0;
        for i in 0..24 {
            let u = [(i % 8) as u32, (i / 8) as u32];
            let oracle = fog::evaluate(
                w,
                u,
                Pixel {
                    original: originals[i],
                    background: base,
                    back_depth: bds[i],
                    front: fs[i],
                    front_depth: fds[i],
                    mask: masks[i],
                },
            )
            .map_err(|why| format!("{why:?}"))?;
            for (a, b) in positive.color[i].into_iter().zip(oracle.color) {
                if (f64::from(a) - b).abs() > 0.0007 {
                    return Err("direct actual homogeneous fog color".into());
                }
            }
            for (a, b) in positive.optical[i].into_iter().zip(oracle.optical) {
                if (f64::from(a) - b).abs() > 0.0008 {
                    return Err("direct actual homogeneous optical".into());
                }
            }
            if positive.diagnostic[i] != oracle.diagnostic.map(|x| x as f32)
                || positive.diagnostic[i][2] != 1.
                || positive.color[i][3].to_bits() != base[3].to_bits()
            {
                return Err("direct actual coverage/count/alpha".into());
            }
            let analytic = (-sigma * f64::from(positive.optical[i][0])).exp();
            if (f64::from(positive.optical[i][2]) - analytic).abs() > 0.0001 {
                return Err("direct actual Beer-Lambert homogeneous analytic".into());
            }
            split += usize::from(positive.diagnostic[i][0] > f.settings.quality.steps() as f32);
        }
        if split == 0 || positive.color == originals {
            return Err("direct actual fog witnesses vacuous".into());
        }
        // The homogeneous baseline above has no direct light. Exercise the
        // actual HG phase with a positive known sun at both admitted anisotropy
        // endpoints and opposite directions, on the same real private SRVs.
        // Every pixel is compared to the independent f64 pow oracle; the
        // optical depth and coverage are not affected by angular scattering.
        let mut center_red = Vec::new();
        for (anisotropy, to_sun) in [
            (0.85, [0., 0., 1.]),
            (0.85, [0., 0., -1.]),
            (-0.5, [0., 0., -1.]),
            (-0.5, [0., 0., 1.]),
        ] {
            let mut directed = f;
            directed.settings.anisotropy = anisotropy;
            directed.light.to_sun = to_sun;
            directed.light.direct = [0.5, 0.25, 0.125];
            let Action::Apply(phase_work) = Planner::default()
                .plan(true, directed, Some(inputs))
                .map_err(|why| format!("{why:?}"))?
            else {
                return Err("direct positive HG endpoint not admitted".into());
            };
            let actual = run(&phase_work.constants(), &back_depth, &front_depth)?;
            for i in 0..24 {
                let oracle = fog::evaluate(
                    phase_work,
                    [(i % 8) as u32, (i / 8) as u32],
                    Pixel {
                        original: originals[i],
                        background: base,
                        back_depth: bds[i],
                        front: fs[i],
                        front_depth: fds[i],
                        mask: masks[i],
                    },
                )
                .map_err(|why| format!("{why:?}"))?;
                for (a, b) in actual.color[i].into_iter().zip(oracle.color) {
                    if !a.is_finite() || (f64::from(a) - b).abs() > 0.0007 {
                        return Err("actual direct positive HG endpoint color".into());
                    }
                }
                if actual.color[i][3].to_bits() != base[3].to_bits()
                    || actual.optical[i].map(f32::to_bits) != positive.optical[i].map(f32::to_bits)
                    || actual.diagnostic[i] != positive.diagnostic[i]
                {
                    return Err("actual HG endpoint modified optical/alpha/coverage".into());
                }
            }
            center_red.push(actual.color[12][0]);
            if actual.color == positive.color {
                return Err("actual direct positive HG witness vacuous".into());
            }
        }
        if !(center_red[0] > center_red[1] && center_red[2] > center_red[3]) {
            return Err("actual HG forward/backward anisotropy witness absent".into());
        }
        let unchanged = |out: &Observed| {
            out.color
                .iter()
                .zip(&originals)
                .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
                && out.optical.iter().all(|&x| x == [0.; 4])
                && out.diagnostic.iter().all(|&x| x == [0.; 4])
        };
        for (index, value) in [
            (0, f32::NAN.to_bits()),
            (8, 0),
            (8, 1),
            (8, 0x80000001),
            (11, 1.0f32.to_bits()),
            (12, 2.0f32.to_bits()),
            (15, 1),
            (16, 0x80000001),
            (19, 1),
            (23, 1),
            (27, 1),
            (30, 17),
            (31, 1),
        ] {
            let mut bad = wire;
            bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            if !unchanged(&run(&bad, &back_depth, &front_depth)?) {
                return Err(
                    format!("malformed fog wire {index}/{value:08x} changed original").into(),
                );
            }
        }
        // Dimensions are checked even on invalid controls before any writes.
        let mut bad_extent = wire;
        bad_extent[112..116].copy_from_slice(&7u32.to_le_bytes());
        let bad = run(&bad_extent, &back_depth, &front_depth)?;
        if [&bad.color, &bad.optical, &bad.diagnostic]
            .into_iter()
            .any(|a| a.iter().any(|&v| v != [7., 8., 9., 10.]))
        {
            return Err("wrong fog extent touched output".into());
        }
        let invalid_at = |out: &Observed, i: usize| {
            out.color[i].map(f32::to_bits) == originals[i].map(f32::to_bits)
                && out.optical[i] == [0.; 4]
                && out.diagnostic[i] == [0.; 4]
        };
        // Known positive pixel1 has nonzero front coverage and geometry.
        let i = 1usize;
        for val in [
            [0., 1., 1., 0.],
            [2., 1., 1., 0.],
            [1., 1., 1., f32::from_bits(1)],
            [1., 1., 1., -f32::from_bits(1)],
            [1., f32::from_bits(1), 1., 0.],
        ] {
            let mut altered = masks;
            altered[i] = val;
            mask.upload(g, &altered)?;
            let out = run(&wire, &back_depth, &front_depth)?;
            if !invalid_at(&out, i) || out.color[5] != positive.color[5] {
                return Err("malformed mask did not isolate exact original".into());
            }
        }
        mask.upload(g, &masks)?;
        for val in [
            [0.25, 0.5, 1., f32::from_bits(1)],
            [-f32::from_bits(1), 0.5, 1., 0.25],
            [0.25, 0.5, 1., 0.5],
        ] {
            let mut changed = fs;
            changed[i] = val;
            front.upload(g, &changed)?;
            let out = run(&wire, &back_depth, &front_depth)?;
            if !invalid_at(&out, i) || out.color[5] != positive.color[5] {
                return Err("malformed front/decomposition altered original".into());
            }
        }
        front.upload(g, &fs)?;
        for val in [bds[i], 1., f32::NAN, -f32::from_bits(1)] {
            let mut changed = fds;
            changed[i] = val;
            let invalid = depth(&changed)?;
            let out = run(&wire, &back_depth, &invalid)?;
            if !invalid_at(&out, i) || out.color[5] != positive.color[5] {
                return Err("invalid front depth did not preserve original".into());
            }
        }
        let mut changed = bds;
        changed[i] = 1.;
        let invalid = depth(&changed)?;
        let out = run(&wire, &invalid, &front_depth)?;
        if !invalid_at(&out, i) || out.color[5] != positive.color[5] {
            return Err("unknown opaque depth accepted as implicit sky".into());
        }
        // Existing valid original alpha, signed zero, and positive subnormal raw
        // RGB are unchanged by a defensive no-fog wire; no fabricated value.
        let mut raw = originals.clone();
        raw[0] = [-0., f32::from_bits(1), 0., -0.];
        original.upload(g, &raw)?;
        let mut off = wire;
        off[32..36].copy_from_slice(&0u32.to_le_bytes());
        let result = run(&off, &back_depth, &front_depth)?;
        if result.color[0].map(f32::to_bits) != raw[0].map(f32::to_bits)
            || result.diagnostic[0] != [0.; 4]
            || result.optical[0] != [0.; 4]
        {
            return Err("defensive fog no-op lost original raw bits".into());
        }
        // Positive-conditioned mixed coverage with a subnormal weighted
        // intermediate has explicitly canonical SM5 FTZ semantics. Other RGB
        // components and medium remain genuinely active.
        let mut mixed_bases = bases;
        let mut mixed_front = fs;
        let mut mixed_originals = originals.clone();
        mixed_bases[i][0] = f32::MIN_POSITIVE;
        mixed_front[i][0] = 2. * f32::MIN_POSITIVE;
        mixed_originals[i] = fog::compose_original(mixed_bases[i], mixed_front[i], true).unwrap();
        assert_eq!(mixed_originals[i][0].to_bits(), f32::MIN_POSITIVE.to_bits());
        background.upload(g, &mixed_bases)?;
        front.upload(g, &mixed_front)?;
        original.upload(g, &mixed_originals)?;
        let mixed = run(&wire, &back_depth, &front_depth)?;
        let oracle = fog::evaluate(
            w,
            [1, 0],
            Pixel {
                original: mixed_originals[i],
                background: mixed_bases[i],
                back_depth: bds[i],
                front: mixed_front[i],
                front_depth: fds[i],
                mask: masks[i],
            },
        )
        .map_err(|why| format!("{why:?}"))?;
        if mixed.diagnostic[i][2] != 1.
            || mixed.color[i]
                .into_iter()
                .zip(oracle.color)
                .any(|(a, b)| !a.is_finite() || (f64::from(a) - b).abs() > 0.0007)
        {
            return Err("positive conditioned mixed FTZ decomposition mismatch".into());
        }
        mixed_originals[i][0] = -f32::from_bits(1);
        original.upload(g, &mixed_originals)?;
        let invalid = run(&wire, &back_depth, &front_depth)?;
        if invalid.color[i] != [0.; 4]
            || invalid.diagnostic[i] != [0.; 4]
            || invalid.optical[i] != [0.; 4]
            || invalid.color[5] != positive.color[5]
        {
            return Err("malformed original not isolated diagnostic zero".into());
        }
        background.upload(g, &bases)?;
        front.upload(g, &fs)?;
        original.upload(g, &originals)?;
        if run(&wire, &back_depth, &front_depth)? != positive {
            return Err("direct fog positive did not restore".into());
        }
        Ok(())
    }
}
