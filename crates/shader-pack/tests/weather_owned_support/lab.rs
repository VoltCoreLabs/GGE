//! Private actual native source provider with authoritative owner token, and transactional
//! weather planner commit only after successful native submission. No external game input.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer,
};
use gge_shader_pack::{
    SurfaceMotionPack, WeatherLightPack,
    weather_light::{self as wl, Action, Frame, Inputs, Planner, Proven, Role, Work},
};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::*;
/// Source-side explicit owned chart; not optional effect scratch. A private Rc
/// token binds the weather timeline to this actual provider, even across a
/// multi-second interval where previous image-motion is correctly unavailable.
pub(super) struct Provider<'a> {
    g: &'a Gpu,
    producer: producer::Producer<'a>,
    owner: Rc<()>,
}
pub(super) struct Source<'a> {
    owner: Rc<()>,
    geometry: producer::Loan<'a>,
    direct: Tex,
    ambient: Tex,
    sky: Tex,
    mask: Tex,
}
#[derive(Debug, PartialEq)]
pub(super) struct SourceObserved {
    pub direct: Image,
    pub ambient: Image,
    pub sky: Image,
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
        let direct = source()?;
        let ambient = source()?;
        let sky = source()?;
        let mask = source()?;
        direct.upload(self.g, &chart.direct)?;
        ambient.upload(self.g, &chart.ambient)?;
        sky.upload(self.g, &chart.sky)?;
        mask.upload(self.g, &chart.mask)?;
        Ok(Source {
            owner: Rc::clone(&self.owner),
            geometry,
            direct,
            ambient,
            sky,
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
    pub fn spoof_direct_for_fixture(&mut self) {
        self.direct.srv = self.ambient.srv.clone();
    }
    pub fn has_image_predecessor(&self) -> bool {
        self.geometry.previous().is_some()
    }
    pub fn base(&self) -> &Tex {
        &self.geometry.current().original
    }
    pub fn observe(&self, g: &Gpu) -> R<SourceObserved> {
        Ok(SourceObserved {
            direct: g.floats(&self.direct)?,
            ambient: g.floats(&self.ambient)?,
            sky: g.floats(&self.sky)?,
            mask: g.floats(&self.mask)?,
        })
    }
    fn inputs(&self, g: &Gpu) -> R<Inputs> {
        let stamp = self.geometry.frame().stamp;
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        Ok(Inputs {
            base: p(self.base(), Role::Base)?,
            direct: p(&self.direct, Role::Direct)?,
            ambient: p(&self.ambient, Role::Ambient)?,
            sky: p(&self.sky, Role::ExplicitSky)?,
            mask: p(&self.mask, Role::Mask)?,
            depth: p(&self.geometry.current().depth, Role::Depth)?,
        })
    }
}
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    shader: ID3D11ComputeShader,
    cb: ID3D11Buffer,
    output: Tex,
    diagnostic: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, pack: &WeatherLightPack) -> R<Self> {
        let e = f.geometry.extent;
        Ok(Self {
            extent: e,
            generation: f.geometry.stamp.generation,
            shader: g.cs(&pack.color)?,
            cb: g.buffer(wl::CONSTANT_BYTES as u32, D3D11_BIND_CONSTANT_BUFFER, None)?,
            output: Tex::new(g, e, Kind::Output, None)?,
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
    pub diagnostic: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a WeatherLightPack,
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
    writes: [Option<ID3D11UnorderedAccessView>; 2],
    e: [u32; 2],
) {
    // SAFETY: private serialized owned context, verified exact view roles, clear all touched slots.
    unsafe {
        g.ctx.CSSetShader(shader, None);
        g.ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
        g.ctx.CSSetShaderResources(0, Some(&reads));
        g.ctx
            .CSSetUnorderedAccessViews(0, 2, Some(writes.as_ptr()), None);
        g.ctx.Dispatch(e[0].div_ceil(8), e[1].div_ceil(8), 1);
        let none = [None, None];
        g.ctx
            .CSSetUnorderedAccessViews(0, 2, Some(none.as_ptr()), None);
        g.ctx
            .CSSetShaderResources(0, Some(&[None, None, None, None, None, None]));
        g.ctx.CSSetConstantBuffers(0, Some(&[None]));
        g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: &'a WeatherLightPack) -> Self {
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
        if f.geometry != source.geometry.frame() {
            return Err("retagged weather geometry loan".into());
        }
        if self
            .owner
            .as_ref()
            .is_some_and(|p| !Rc::ptr_eq(p, &source.owner))
        {
            return Err("foreign weather source owner".into());
        }
        let g = self.g;
        let base = source.base();
        // OFF is still an actual owned native original, not a way to receive or
        // pin a texture created by another D3D11 device. Read-only evidence before
        // owner adoption/attempt mutation; no optional shader or scratch work.
        let qualified = (|| -> R<Option<Inputs>> {
            let base_view = base.evidence(g)?;
            if base_view.format != gge_shader_pack::ao::Format::Float4
                || base_view.extent != f.geometry.extent
                || base_view.samples != 1
                || base_view.mip != 0
                || base_view.slice != 0
            {
                return Err("invalid actual weather base view before owner admission".into());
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
            .map_err(|why| format!("weather planner {why:?}"))?;
        let Action::Apply(w) = action else {
            return Ok(Receipt {
                texture: base.tex.clone(),
                work: None,
            });
        };
        let e = f.geometry.extent;
        if self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != e || r.generation != f.geometry.stamp.generation)
        {
            self.resources = Some(Resources::new(g, f, self.pack)?);
        }
        let r = self
            .resources
            .as_ref()
            .ok_or("no owned weather resources")?;
        let depth = &source.geometry.current().depth;
        let v = |t: &Tex| t.evidence(g);
        wl::validate_views(
            e,
            &[
                v(base)?,
                v(&source.direct)?,
                v(&source.ambient)?,
                v(&source.sky)?,
                v(&source.mask)?,
                v(depth)?,
                v(&r.output)?,
                v(&r.diagnostic)?,
            ],
        )
        .map_err(|why| format!("weather actual native binding roles {why:?}"))?;
        let wire = w
            .constants()
            .map_err(|why| format!("weather wire {why:?}"))?;
        let reads = [
            base.read_view()?,
            source.direct.read_view()?,
            source.ambient.read_view()?,
            source.sky.read_view()?,
            source.mask.read_view()?,
            depth.read_view()?,
        ];
        let writes = [r.output.write_view()?, r.diagnostic.write_view()?];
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
            .ok_or("weather dispatch counter overflow")?;
        self.planner
            .commit(w)
            .map_err(|why| format!("weather commit {why:?}"))?;
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(w),
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let work = receipt.work.ok_or("no weather observation for bypass")?;
        let r = self
            .resources
            .as_ref()
            .ok_or("weather output unavailable")?;
        if self.planner.committed() != Some(work) || id(&receipt.texture)? != id(&r.output.tex)? {
            return Err("stale weather observation cannot label overwritten scratch".into());
        }
        Ok(Observed {
            color: self.g.floats(&r.output)?,
            diagnostic: self.g.floats(&r.diagnostic)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self
            .resources
            .as_ref()
            .ok_or("no retained weather output")?;
        unsafe {
            self.g.ctx.ClearUnorderedAccessViewFloat(
                r.output.uav.as_ref().ok_or("no output UAV")?,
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
                    .ok_or("no retained weather output")?
                    .output,
            )?
            .iter()
            .all(|&v| v == [17., 18., 19., 0.25]))
    }
    /// Actual native differential shader probes in separate scratch, never an
    /// accepted weather receipt or source timeline mutation.
    pub fn defence(&self, mut f: Frame) -> R<()> {
        let g = self.g;
        f.geometry.extent = [8, 3];
        let e = f.geometry.extent;
        let r = Resources::new(g, f, self.pack)?;
        let rgba = || Tex::new(g, e, Kind::Input, None);
        let b = rgba()?;
        let d = rgba()?;
        let a = rgba()?;
        let sky = rgba()?;
        let mask = rgba()?;
        let mut depths = [0.75f32; 24];
        depths[16..].fill(1.);
        let db: Vec<_> = depths.iter().flat_map(|x| x.to_le_bytes()).collect();
        let depth = Tex::new(g, e, Kind::Depth, Some(&db))?;
        let base = [1., 2., 3., 0.5];
        let bases = [base; 24];
        let mut direct = [[0.5, 0.5, 0.5, 0.]; 24];
        let mut ambient = [[0.25, 0.5, 0.75, 0.]; 24];
        let mut skies = [[0.; 4]; 24];
        let mut masks = [[1., 0., 1., 0.]; 24];
        for i in 16..24 {
            direct[i] = [0.; 4];
            ambient[i] = [0.; 4];
            skies[i] = [0.5, 0.5, 1., 0.];
            masks[i] = [0., 1., 1., 0.];
        }
        b.upload(g, &bases)?;
        d.upload(g, &direct)?;
        a.upload(g, &ambient)?;
        sky.upload(g, &skies)?;
        mask.upload(g, &masks)?;
        let l = wl::Lighting::new([2., 0.5, 1.], [0.5, 1., 2.], [0.5, 1., 1.5]);
        let wire = l.constants(e).map_err(|why| format!("{why:?}"))?;
        let run = |wire: &[u8; wl::CONSTANT_BYTES]| -> R<(Image, Image)> {
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.cb, 0, None, wire.as_ptr().cast(), 0, 0);
            }
            dispatch(
                g,
                &r.shader,
                &r.cb,
                [
                    b.read_view()?,
                    d.read_view()?,
                    a.read_view()?,
                    sky.read_view()?,
                    mask.read_view()?,
                    depth.read_view()?,
                ],
                [r.output.write_view()?, r.diagnostic.write_view()?],
                e,
            );
            Ok((g.floats(&r.output)?, g.floats(&r.diagnostic)?))
        };
        let positive = run(&wire)?;
        if positive.0[..16] != [[1.375, 1.75, 3.75, 0.5]; 16]
            || positive.0[16..] != [[0.75, 2., 3.5, 0.5]; 8]
            || positive.1[..16] != [[1., 1., 1., 0.]; 16]
            || positive.1[16..] != [[1., 2., 1., 0.]; 8]
        {
            return Err("weather direct native geometry/sky positive baseline failed".into());
        }
        let unchanged = |out: &(Image, Image)| {
            out.0.iter().all(|&x| x == base) && out.1.iter().all(|&x| x == [0.; 4])
        };
        for (i, v) in [
            (0, f32::NAN.to_bits()),
            (0, 0x80000001),
            (0, 1),
            (0, 2.1f32.to_bits()),
            (3, 1),
            (7, 0x80000001),
            (11, 1),
            (14, 1),
            (15, 1),
        ] {
            let mut bad = wire;
            bad[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            unsafe {
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.output.uav.as_ref().unwrap(),
                    &[7., 8., 9., 10.],
                );
                g.ctx.ClearUnorderedAccessViewFloat(
                    r.diagnostic.uav.as_ref().unwrap(),
                    &[11., 12., 13., 14.],
                );
            }
            if !unchanged(&run(&bad)?) {
                return Err(
                    "positive-capable weather malformed wire did not return original".into(),
                );
            }
        }
        let mut bad = wire;
        bad[48..52].copy_from_slice(&9u32.to_le_bytes());
        unsafe {
            g.ctx
                .ClearUnorderedAccessViewFloat(r.output.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
            g.ctx.ClearUnorderedAccessViewFloat(
                r.diagnostic.uav.as_ref().unwrap(),
                &[11., 12., 13., 14.],
            );
        }
        let sent = run(&bad)?;
        if sent.0.iter().any(|&a| a != [7., 8., 9., 10.])
            || sent.1.iter().any(|&a| a != [11., 12., 13., 14.])
        {
            return Err("wrong weather dimensions wrote sentinels".into());
        }
        let mut m = masks;
        m[0] = [0., 1., 1., 0.];
        m[16] = [1., 0., 1., 0.];
        m[1] = [1., 0., 1., f32::from_bits(1)];
        m[17] = [0., 1., 1., f32::from_bits(0x80000001)];
        mask.upload(g, &m)?;
        let out = run(&wire)?;
        for i in [0, 1, 16, 17] {
            if out.0[i] != base || out.1[i] != [0.; 4] {
                return Err("weather malformed mask/depth weather authority accepted".into());
            }
        }
        if out.0[2] != positive.0[2] || out.0[18] != positive.0[18] {
            return Err("weather malformed pixel changed unrelated qualified lane".into());
        }
        mask.upload(g, &masks)?;
        let mut dd = direct;
        let mut aa = ambient;
        let mut ss = skies;
        dd[0] = [f32::from_bits(1), 0.5, 0.5, 0.];
        dd[1] = [f32::from_bits(0x80000001), 0.5, 0.5, 0.];
        dd[2] = [1., 0.5, 0.5, 0.];
        aa[2] = [f32::MIN_POSITIVE, 0.5, 0.5, 0.];
        dd[3] = [0.5, 0.5, 0.5, 0.];
        aa[3] = [f32::from_bits(0x3f000001), 0.5, 0.5, 0.];
        dd[4][3] = f32::from_bits(1);
        ss[16] = [f32::from_bits(0x80000001), 0.5, 1., 0.];
        ss[17] = [2., 0.5, 1., 0.];
        d.upload(g, &dd)?;
        a.upload(g, &aa)?;
        sky.upload(g, &ss)?;
        let out = run(&wire)?;
        for i in [0, 1, 2, 3, 4, 16, 17] {
            if out.0[i] != base || out.1[i] != [0.; 4] {
                return Err(
                    "weather invalid raw component decomposition tinted another channel".into(),
                );
            }
        }
        if out.0[5] != positive.0[5] || out.0[18] != positive.0[18] {
            return Err("weather invalid decomposition changed another pixel".into());
        }
        d.upload(g, &direct)?;
        a.upload(g, &ambient)?;
        sky.upload(g, &skies)?;
        if run(&wire)? != positive {
            return Err("weather native baseline not exactly restored".into());
        }
        let raw = [-0.0, f32::from_bits(1), 0.5, -0.0f32];
        let raw_b = [raw; 24];
        b.upload(g, &raw_b)?;
        let mut raw_d = [[0., 0., 0.25, 0.]; 24];
        raw_d[16..].fill([0.; 4]);
        let mut raw_s = [[0.; 4]; 24];
        raw_s[16..].fill([0., 0., 0.25, 0.]);
        d.upload(g, &raw_d)?;
        a.upload(g, &[[0.; 4]; 24])?;
        sky.upload(g, &raw_s)?;
        let identity = wl::Lighting::IDENTITY
            .constants(e)
            .map_err(|why| format!("{why:?}"))?;
        let bits = raw.map(f32::to_bits);
        if g.floats(&b)?.iter().any(|v| v.map(f32::to_bits) != bits)
            || run(&identity)?
                .0
                .iter()
                .any(|v| v.map(f32::to_bits) != bits)
        {
            return Err("weather identity lost actual signed-zero/subnormal original bits".into());
        }
        let active = wl::Lighting::new([2.; 3], [1.; 3], [2.; 3])
            .constants(e)
            .map_err(|why| format!("{why:?}"))?;
        let want = [-0.0, f32::from_bits(1), 0.75, -0.0f32].map(f32::to_bits);
        if run(&active)?.0.iter().any(|v| v.map(f32::to_bits) != want) {
            return Err("weather active component changed raw inactive channels".into());
        }
        let spoof = Tex {
            tex: b.tex.clone(),
            srv: d.srv.clone(),
            uav: None,
            rtv: None,
            dsv: None,
        };
        if spoof.evidence(g).is_ok() {
            return Err("weather qualified actual foreign native SRV".into());
        }
        Ok(())
    }
}
