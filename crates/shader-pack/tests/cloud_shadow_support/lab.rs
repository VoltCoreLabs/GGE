//! Private actual native source provider with authoritative owner token, and transactional
//! cloud shadow planner commit only after successful native submission. No external game input.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer,
};
use gge_shader_pack::{
    CloudShadowPack, SurfaceMotionPack,
    cloud_shadow::{self, Action, Frame, Inputs, Planner, Proven, Role, Work},
};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::*;
/// Source-side explicit owned chart; not optional effect scratch. A private Rc
/// token binds the cloud shadow owner to this actual provider, across
/// multiple independently qualified frames without image feedback.
pub(super) struct Provider<'a> {
    g: &'a Gpu,
    producer: producer::Producer<'a>,
    owner: Rc<()>,
    volume: Option<gge_shader_pack::cloud::temporal::Frame>,
}
pub(super) struct Source<'a> {
    owner: Rc<()>,
    geometry: producer::Loan<'a>,
    volume: gge_shader_pack::cloud::temporal::Frame,
    direct: Tex,
    mask: Tex,
}
pub(super) type SourceObserved = Vec<cloud_shadow::Pixel>;
pub(super) fn qualified_chart(f: Frame, native: &producer::Observed) -> SourceObserved {
    let mut image = chart::chart(f);
    for (i, p) in image.iter_mut().enumerate() {
        p.base = native.original[i];
        p.depth = native.depth[i];
        p.normal = native.normal[i];
    }
    image
}
/// Exact cloud owner identity includes raw floating-point fields, even an
/// invalid optional proposal. A genuinely newer same-owner invalid volume can
/// therefore consume/retire the previous receipt instead of masquerading as
/// a foreign proposal. Never silently compare only the sequence or camera.
fn same_volume(
    a: gge_shader_pack::cloud::temporal::Frame,
    b: gge_shader_pack::cloud::temporal::Frame,
) -> bool {
    let bits3 = |v: [f32; 3]| v.map(f32::to_bits);
    let bits2 = |v: [f32; 2]| v.map(f32::to_bits);
    let ac = a.camera;
    let bc = b.camera;
    let ap = a.params.cloud;
    let bp = b.params.cloud;
    a.generation == b.generation
        && a.sequence == b.sequence
        && a.extent == b.extent
        && a.quality == b.quality
        && a.cut == b.cut
        && bits3(ac.origin) == bits3(bc.origin)
        && bits3(ac.right) == bits3(bc.right)
        && bits3(ac.up) == bits3(bc.up)
        && bits3(ac.forward) == bits3(bc.forward)
        && bits2(ac.tan_half_fov) == bits2(bc.tan_half_fov)
        && bits3(ap.origin) == bits3(bp.origin)
        && ap.time_seconds.to_bits() == bp.time_seconds.to_bits()
        && bits3(ap.box_min) == bits3(bp.box_min)
        && bits3(ap.box_max) == bits3(bp.box_max)
        && ap.extinction_per_meter.to_bits() == bp.extinction_per_meter.to_bits()
        && ap.variation.to_bits() == bp.variation.to_bits()
        && bits2(ap.wind) == bits2(bp.wind)
        && ap.noise_scale.to_bits() == bp.noise_scale.to_bits()
        && bits3(ap.sun_direction) == bits3(bp.sun_direction)
        && ap.anisotropy.to_bits() == bp.anisotropy.to_bits()
        && bits3(ap.sun_radiance) == bits3(bp.sun_radiance)
        && bits3(ap.ambient) == bits3(bp.ambient)
        && ap.steps == bp.steps
        && ap.seed == bp.seed
        && a.params.weather.from == b.params.weather.from
        && a.params.weather.to == b.params.weather.to
        && a.params.weather.fraction.to_bits() == b.params.weather.fraction.to_bits()
}
impl<'a> Provider<'a> {
    pub fn new(g: &'a Gpu, pack: &SurfaceMotionPack) -> R<Self> {
        Ok(Self {
            g,
            producer: producer::Producer::new(g, pack)?,
            owner: Rc::new(()),
            volume: None,
        })
    }
    pub fn draw(&mut self, f: Frame) -> R<()> {
        self.producer.draw(f.geometry)?;
        self.volume = Some(f.volume);
        Ok(())
    }
    pub fn loan(&self) -> R<Source<'_>> {
        let geometry = self.producer.loan()?;
        let volume = self.volume.ok_or("no owned cloud source")?;
        let f = Frame {
            geometry: geometry.frame(),
            volume,
            strength: 1.,
        };
        let pixels = chart::chart(f);
        let direct = Tex::new(self.g, f.geometry.extent, Kind::Input, None)?;
        let mask = Tex::new(self.g, f.geometry.extent, Kind::Input, None)?;
        direct.upload(self.g, &pixels.iter().map(|p| p.direct).collect::<Vec<_>>())?;
        mask.upload(self.g, &pixels.iter().map(|p| p.mask).collect::<Vec<_>>())?;
        Ok(Source {
            owner: Rc::clone(&self.owner),
            geometry,
            volume,
            direct,
            mask,
        })
    }
    pub fn observe(&self) -> R<producer::Observed> {
        self.producer.observe()
    }
}
impl Source<'_> {
    pub fn spoof_direct_for_fixture(&mut self) {
        self.direct.srv = self.mask.srv.clone();
    }
    pub fn has_image_predecessor(&self) -> bool {
        self.geometry.previous().is_some()
    }
    pub fn base(&self) -> &Tex {
        &self.geometry.current().original
    }
    fn read_textures(&self) -> [&Tex; 5] {
        let geo = self.geometry.current();
        [
            &geo.original,
            &self.direct,
            &geo.depth,
            &geo.normal,
            &self.mask,
        ]
    }
    pub fn observe(&self, g: &Gpu) -> R<SourceObserved> {
        read_input_pixels(g, self.read_textures())
    }
    fn inputs(&self, g: &Gpu) -> R<Inputs> {
        let stamp = self.geometry.frame().stamp;
        let [o, a, d, n, m] = self.read_textures();
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        Ok(Inputs {
            original: p(o, Role::Original)?,
            direct: p(a, Role::Direct)?,
            depth: p(d, Role::Depth)?,
            normal: p(n, Role::Normal)?,
            mask: p(m, Role::Mask)?,
        })
    }
}
fn read_input_pixels(g: &Gpu, textures: [&Tex; 5]) -> R<SourceObserved> {
    let [o, a, d, n, m] = textures;
    let base = g.floats(o)?;
    let direct = g.floats(a)?;
    let depth = g.depth(d)?;
    let normal = g.floats(n)?;
    let mask = g.floats(m)?;
    let len = base.len();
    if [direct.len(), depth.len(), normal.len(), mask.len()]
        .into_iter()
        .any(|n| n != len)
    {
        return Err("actual cloud shadow source extent".into());
    }
    Ok((0..len)
        .map(|i| cloud_shadow::Pixel {
            base: base[i],
            direct: direct[i],
            depth: depth[i],
            normal: normal[i],
            mask: mask[i],
        })
        .collect())
}
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    shader: ID3D11ComputeShader,
    cb: ID3D11Buffer,
    receiver_cb: ID3D11Buffer,
    output: Tex,
    optical: Tex,
    diagnostic: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, pack: &CloudShadowPack) -> R<Self> {
        let e = f.geometry.extent;
        Ok(Self {
            extent: e,
            generation: f.geometry.stamp.generation,
            shader: g.cs(&pack.shadow)?,
            cb: g.buffer(
                cloud_shadow::CLOUD_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            output: Tex::new(g, e, Kind::Output, None)?,
            receiver_cb: g.buffer(
                cloud_shadow::RECEIVER_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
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
    pack: &'a CloudShadowPack,
    resources: Option<Resources>,
    owner: Option<Rc<()>>,
    planner: Planner,
    dispatches: u64,
}
fn dispatch(
    g: &Gpu,
    r: &Resources,
    reads: [Option<ID3D11ShaderResourceView>; 5],
    writes: [Option<ID3D11UnorderedAccessView>; 3],
) {
    // SAFETY: private serialized native context; sparse actual reflected slots,
    // both exact constant buffers, clear all touched slots on submission.
    unsafe {
        g.ctx.CSSetShader(&r.shader, None);
        g.ctx
            .CSSetConstantBuffers(0, Some(&[Some(r.cb.clone()), Some(r.receiver_cb.clone())]));
        g.ctx.CSSetShaderResources(2, Some(&reads));
        g.ctx
            .CSSetUnorderedAccessViews(2, 3, Some(writes.as_ptr()), None);
        g.ctx
            .Dispatch(r.extent[0].div_ceil(8), r.extent[1].div_ceil(8), 1);
        let none = [None, None, None];
        g.ctx
            .CSSetUnorderedAccessViews(2, 3, Some(none.as_ptr()), None);
        g.ctx
            .CSSetShaderResources(2, Some(&[None, None, None, None, None]));
        g.ctx.CSSetConstantBuffers(0, Some(&[None, None]));
        g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: &'a CloudShadowPack) -> Self {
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
        if f.geometry != source.geometry.frame() || enabled && !same_volume(f.volume, source.volume)
        {
            return Err("retagged cloud shadow geometry/volume loan".into());
        }
        if self
            .owner
            .as_ref()
            .is_some_and(|p| !Rc::ptr_eq(p, &source.owner))
        {
            return Err("foreign cloud shadow source owner".into());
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
                return Err(
                    "invalid actual cloud shadow original view before owner admission".into(),
                );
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
            .map_err(|why| format!("cloud shadow planner {why:?}"))?;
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
            .ok_or("no owned cloud shadow resources")?;
        let [o, a, d, n, m] = source.read_textures();
        let v = |t: &Tex| t.evidence(g);
        cloud_shadow::validate_views(
            e,
            &[
                v(o)?,
                v(a)?,
                v(d)?,
                v(n)?,
                v(m)?,
                v(&r.output)?,
                v(&r.optical)?,
                v(&r.diagnostic)?,
            ],
        )
        .map_err(|why| format!("cloud shadow actual native binding roles {why:?}"))?;
        let (cloud, receiver) = w.constants().map_err(|why| format!("{why:?}"))?;
        let reads = [
            o.read_view()?,
            a.read_view()?,
            d.read_view()?,
            n.read_view()?,
            m.read_view()?,
        ];
        let writes = [
            r.output.write_view()?,
            r.optical.write_view()?,
            r.diagnostic.write_view()?,
        ];
        unsafe {
            g.ctx
                .UpdateSubresource(&r.cb, 0, None, cloud.as_ptr().cast(), 0, 0);
            g.ctx
                .UpdateSubresource(&r.receiver_cb, 0, None, receiver.as_ptr().cast(), 0, 0);
        }
        dispatch(g, r, reads, writes);
        g.device_ok()?;
        self.dispatches = self
            .dispatches
            .checked_add(1)
            .ok_or("cloud shadow dispatch counter overflow")?;
        self.planner
            .commit(w)
            .map_err(|why| format!("cloud shadow commit {why:?}"))?;
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(w),
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let work = receipt
            .work
            .ok_or("no cloud shadow observation for bypass")?;
        let r = self
            .resources
            .as_ref()
            .ok_or("cloud shadow output unavailable")?;
        if self.planner.committed() != Some(work) || id(&receipt.texture)? != id(&r.output.tex)? {
            return Err("stale cloud shadow observation cannot label overwritten scratch".into());
        }
        Ok(Observed {
            color: self.g.floats(&r.output)?,
            optical: self.g.floats(&r.optical)?,
            diagnostic: self.g.floats(&r.diagnostic)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self
            .resources
            .as_ref()
            .ok_or("no retained cloud shadow output")?;
        for t in [&r.output, &r.optical, &r.diagnostic] {
            unsafe {
                self.g.ctx.ClearUnorderedAccessViewFloat(
                    t.uav.as_ref().ok_or("no cloud shadow UAV")?,
                    &[17., 18., 19., 0.25],
                );
            }
        }
        Ok(())
    }
    pub fn sentinel_retained(&self) -> R<bool> {
        let r = self
            .resources
            .as_ref()
            .ok_or("no retained cloud shadow output")?;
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
    /// Compare actual GPU transmittance and interval against the unchanged
    /// P06.1 march entry for the same actual native ground-to-sun world ray.
    pub fn compare_march(
        &self,
        pack: &gge_shader_pack::CloudTemporalPack,
        w: Work,
        image: &[cloud_shadow::Pixel],
        observed: &Observed,
    ) -> R<usize> {
        let g = self.g;
        let shader = g.cs(&pack.march)?;
        let cb = g.buffer(
            cloud_shadow::CLOUD_BYTES as u32,
            D3D11_BIND_CONSTANT_BUFFER,
            None,
        )?;
        let base = Tex::new(g, [1, 1], Kind::Input, None)?;
        base.upload(g, &[[0., 0., 0., 1.]])?;
        let ray = Tex::new(g, [1, 1], Kind::Input, None)?;
        let output = Tex::new(g, [1, 1], Kind::Output, None)?;
        let scatter = Tex::new(g, [1, 1], Kind::Output, None)?;
        let optical = Tex::new(g, [1, 1], Kind::Output, None)?;
        let f = w.frame();
        let e = f.geometry.extent;
        let sun = f.volume.params.cloud.sun_direction;
        ray.upload(
            g,
            &[[sun[0], sun[1], sun[2], gge_shader_pack::cloud::MAX_DISTANCE]],
        )?;
        let mut count = 0usize;
        for (i, p) in image
            .iter()
            .enumerate()
            .filter(|(i, _)| observed.diagnostic[*i][1] == 1. && observed.diagnostic[*i][2] == 1.)
            .take(3)
        {
            let mut params = f.volume.params;
            params.cloud.origin = cloud_shadow::world_position(
                f.geometry,
                [i as u32 % e[0], i as u32 / e[0]],
                p.depth,
            )
            .map_err(|why| format!("{why:?}"))?;
            let wire = params.constants([1, 1]).map_err(|why| format!("{why:?}"))?;
            let reads = [base.read_view()?, ray.read_view()?];
            let writes = [
                output.write_view()?,
                scatter.write_view()?,
                optical.write_view()?,
            ];
            // Actual original P06.1 program, distinct private source/output
            // textures and exact original slot layout; no shadow shader reused.
            unsafe {
                g.ctx
                    .UpdateSubresource(&cb, 0, None, wire.as_ptr().cast(), 0, 0);
                g.ctx.CSSetShader(&shader, None);
                g.ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
                g.ctx.CSSetShaderResources(0, Some(&reads));
                g.ctx
                    .CSSetUnorderedAccessViews(0, 3, Some(writes.as_ptr()), None);
                g.ctx.Dispatch(1, 1, 1);
                let none = [None, None, None];
                g.ctx
                    .CSSetUnorderedAccessViews(0, 3, Some(none.as_ptr()), None);
                g.ctx.CSSetShaderResources(0, Some(&[None, None]));
                g.ctx.CSSetConstantBuffers(0, Some(&[None]));
                g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
            }
            g.device_ok()?;
            let st = g.floats(&scatter)?[0];
            let geo = g.floats(&optical)?[0];
            let shadow = observed.optical[i];
            if [st[3], geo[1], geo[2]]
                .into_iter()
                .zip([shadow[2], shadow[0], shadow[1]])
                .any(|(a, b)| !a.is_finite() || (a - b).abs() > 0.0003)
                || geo[3] != gge_shader_pack::cloud::MAX_DISTANCE
                || st[3] >= 1.
            {
                return Err(format!("actual original march density vs shadow ground ray {i}: {st:?} {geo:?} vs {shadow:?}").into());
            }
            count += 1;
        }
        Ok(count)
    }
    /// Actual native positive-conditioned defensive wire/source probes.
    pub fn defence(&self, w: Work, image: &[cloud_shadow::Pixel]) -> R<()> {
        use cloud_shadow::Pixel;
        let g = self.g;
        let f = w.frame();
        let e = f.geometry.extent;
        let r = Resources::new(g, f, self.pack)?;
        let run = |cloud: &[u8; cloud_shadow::CLOUD_BYTES],
                   receiver: &[u8; cloud_shadow::RECEIVER_BYTES],
                   pixels: &[Pixel]|
         -> R<Observed> {
            let rgba = |pick: fn(Pixel) -> [f32; 4]| -> R<Tex> {
                let t = Tex::new(g, e, Kind::Input, None)?;
                let data: Image = pixels.iter().copied().map(pick).collect();
                t.upload(g, &data)?;
                Ok(t)
            };
            let o = rgba(|p| p.base)?;
            let a = rgba(|p| p.direct)?;
            let n = rgba(|p| p.normal)?;
            let m = rgba(|p| p.mask)?;
            let bytes: Vec<_> = pixels
                .iter()
                .copied()
                .flat_map(|p| p.depth.to_le_bytes())
                .collect();
            let d = Tex::new(g, e, Kind::Depth, Some(&bytes))?;
            let bitwise = |p: Pixel| {
                [p.base, p.direct, p.normal, p.mask, [p.depth, 0., 0., 0.]]
                    .map(|v| v.map(f32::to_bits))
            };
            let actual = read_input_pixels(g, [&o, &a, &d, &n, &m])?;
            if actual.len() != pixels.len()
                || actual
                    .into_iter()
                    .zip(pixels.iter().copied())
                    .any(|(a, b)| bitwise(a) != bitwise(b))
            {
                return Err("actual direct cloud shadow source upload mismatch".into());
            }
            let v = |t: &Tex| t.evidence(g);
            cloud_shadow::validate_views(
                e,
                &[
                    v(&o)?,
                    v(&a)?,
                    v(&d)?,
                    v(&n)?,
                    v(&m)?,
                    v(&r.output)?,
                    v(&r.optical)?,
                    v(&r.diagnostic)?,
                ],
            )
            .map_err(|why| format!("{why:?}"))?;
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.cb, 0, None, cloud.as_ptr().cast(), 0, 0);
                g.ctx
                    .UpdateSubresource(&r.receiver_cb, 0, None, receiver.as_ptr().cast(), 0, 0);
                for t in [&r.output, &r.optical, &r.diagnostic] {
                    g.ctx
                        .ClearUnorderedAccessViewFloat(t.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
                }
            }
            dispatch(
                g,
                &r,
                [
                    o.read_view()?,
                    a.read_view()?,
                    d.read_view()?,
                    n.read_view()?,
                    m.read_view()?,
                ],
                [
                    r.output.write_view()?,
                    r.optical.write_view()?,
                    r.diagnostic.write_view()?,
                ],
            );
            g.device_ok()?;
            Ok(Observed {
                color: g.floats(&r.output)?,
                optical: g.floats(&r.optical)?,
                diagnostic: g.floats(&r.diagnostic)?,
            })
        };
        let (cloud, receiver) = w.constants().map_err(|why| format!("{why:?}"))?;
        let baseline = run(&cloud, &receiver, image)?;
        let i = baseline
            .diagnostic
            .iter()
            .position(|v| v[1] == 1. && v[2] == 1.)
            .ok_or("no direct positive cloud shadow")?;
        let ui = image
            .iter()
            .position(|p| p.mask[0] == 0.)
            .ok_or("no unqualified native receiver")?;
        if baseline.color[i] == image[i].base || !baseline.color[i].into_iter().all(f32::is_finite)
        {
            return Err("positive native cloud shadow vacuous".into());
        }
        let unchanged = |out: &Observed, pixels: &[Pixel], i: usize| {
            out.color[i].map(f32::to_bits) == pixels[i].base.map(f32::to_bits)
                && out.optical[i] == [0., 0., 1., 0.]
                && out.diagnostic[i] == [0.; 4]
        };
        for (index, value) in [
            (3, f32::NAN.to_bits()),
            (7, 0),
            (7, 1),
            (7, 0x80000001),
            (13, 1),
            (15, 0),
            (17, 0),
            (23, 1),
            (27, 0x80000001),
            (30, 17),
            (32, 0),
            (32, 0x80000001),
            (33, 0),
        ] {
            let mut bad = cloud;
            bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            let out = run(&bad, &receiver, image)?;
            if (0..image.len()).any(|i| !unchanged(&out, image, i)) {
                return Err(format!("malformed cloud density b0 {index}/{value:08x}").into());
            }
        }
        for (index, value) in [
            (0, f32::NAN.to_bits()),
            (4, 0),
            (4, 1),
            (4, 0x80000001),
            (5, 1),
            (6, 0x80000001),
            (7, 1),
        ] {
            let mut bad = receiver;
            bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            let out = run(&cloud, &bad, image)?;
            if (0..image.len()).any(|i| !unchanged(&out, image, i)) {
                return Err(format!("malformed receiver b1 {index}/{value:08x}").into());
            }
        }
        let mut horizon = cloud;
        horizon[17 * 4..18 * 4].copy_from_slice(&0f32.to_le_bytes());
        horizon[18 * 4..19 * 4].copy_from_slice(&1f32.to_le_bytes());
        let out = run(&horizon, &receiver, image)?;
        if (0..image.len()).any(|i| !unchanged(&out, image, i)) {
            return Err("actual unit horizontal sun scheduled shadow".into());
        }
        let mut bad_extent = cloud;
        bad_extent[112..116].copy_from_slice(&(e[0] - 1).to_le_bytes());
        let out = run(&bad_extent, &receiver, image)?;
        if [&out.color, &out.optical, &out.diagnostic]
            .into_iter()
            .any(|a| a.iter().any(|v| *v != [7., 8., 9., 10.]))
        {
            return Err("wrong actual cloud shadow extent touched scratch".into());
        }
        for mask in [
            [0.; 4],
            [1., 0., 1., f32::from_bits(1)],
            [1., -f32::from_bits(1), 1., 0.],
            [2., 0., 1., 0.],
        ] {
            let mut p = image.to_vec();
            p[i].mask = mask;
            let out = run(&cloud, &receiver, &p)?;
            if !unchanged(&out, &p, i) {
                return Err("invalid actual ground receiver mask accepted".into());
            }
        }
        let mut p = image.to_vec();
        p[i].depth = 1.;
        let out = run(&cloud, &receiver, &p)?;
        if !unchanged(&out, &p, i) {
            return Err("unknown sky depth cast shadow".into());
        }
        for normal in [[0.; 4], [0., -1., 0., 1.]] {
            let mut p = image.to_vec();
            p[i].normal = normal;
            let out = run(&cloud, &receiver, &p)?;
            if !unchanged(&out, &p, i) {
                return Err("invalid/non-facing actual receiver cast shadow".into());
            }
        }
        let mut above = cloud;
        above[5 * 4..6 * 4].copy_from_slice(&(-5f32).to_le_bytes());
        let out = run(&above, &receiver, image)?;
        if !unchanged(&out, image, i) {
            return Err("receiver already within/above cloud base accepted".into());
        }
        for direct in [
            [image[i].base[0] + 1., 0., 0., 0.],
            [-f32::from_bits(1), 0.125, 0.125, 0.],
            [0.125, 0.125, 0.125, f32::from_bits(1)],
            [0.; 4],
        ] {
            let mut p = image.to_vec();
            p[i].direct = direct;
            let out = run(&cloud, &receiver, &p)?;
            if !unchanged(&out, &p, i) {
                return Err("unqualified actual direct lane altered ambient/base".into());
            }
        }
        let mut p = image.to_vec();
        p[i].base[0] = 0.;
        p[i].direct[0] = 0.;
        let positive = run(&cloud, &receiver, &p)?;
        if positive.diagnostic[i][2] != 1. {
            return Err("raw magnitude positive source control vacuous".into());
        }
        p[i].direct[0] = f32::from_bits(1);
        let out = run(&cloud, &receiver, &p)?;
        if !unchanged(&out, &p, i) {
            return Err("subnormal direct beyond raw zero base accepted".into());
        }
        let mut p = image.to_vec();
        p[ui].base = [-0., f32::from_bits(1), 0., -0.];
        let out = run(&cloud, &receiver, &p)?;
        if !unchanged(&out, &p, ui) {
            return Err("unclassified source raw bits lost".into());
        }
        p[ui].base[0] = -f32::from_bits(1);
        let out = run(&cloud, &receiver, &p)?;
        if out.color[ui] != [0.; 4]
            || out.diagnostic[ui] != [0.; 4]
            || out.optical[ui] != [0., 0., 1., 0.]
        {
            return Err("invalid original did not diagnostic zero".into());
        }
        let mut p = image.to_vec();
        p[i].base[3] = -0.;
        let out = run(&cloud, &receiver, &p)?;
        if out.diagnostic[i][2] != 1. || out.color[i][3].to_bits() != (-0.0f32).to_bits() {
            return Err("active native cloud shadow changed raw alpha".into());
        }
        if run(&cloud, &receiver, image)? != baseline {
            return Err("native cloud shadow positive baseline did not restore".into());
        }
        Ok(())
    }
}
