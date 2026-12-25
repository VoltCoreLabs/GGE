//! Private actual native source provider with authoritative owner token, and transactional
//! material planner commit only after successful native submission. No external game input.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer,
};
use gge_shader_pack::{
    MaterialOwnedPack, SurfaceMotionPack,
    material::{self, Action, Frame, Inputs, Planner, Proven, Role, Work},
};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::*;
/// Source-side explicit owned chart; not optional effect scratch. A private Rc
/// token binds the material timeline to this actual provider, across
/// multiple independently qualified frames without image feedback.
pub(super) struct Provider<'a> {
    g: &'a Gpu,
    producer: producer::Producer<'a>,
    owner: Rc<()>,
}
pub(super) struct Source<'a> {
    owner: Rc<()>,
    geometry: producer::Loan<'a>,
    material: Tex,
    albedo: Tex,
    old_direct: Tex,
    old_ambient: Tex,
    skin: Tex,
}
pub(super) type SourceObserved = Vec<material::Pixel>;
pub(super) fn qualified_chart(
    f: gge_shader_pack::ao::Frame,
    native: &producer::Observed,
) -> SourceObserved {
    let mut image = chart::chart(f);
    for (i, p) in image.iter_mut().enumerate() {
        p.base = native.original[i];
        p.depth = native.depth[i];
        p.normal = native.normal[i];
    }
    image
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
        let pixels = chart::chart(f);
        let source = || Tex::new(self.g, f.extent, Kind::Input, None);
        let material = source()?;
        let albedo = source()?;
        let old_direct = source()?;
        let old_ambient = source()?;
        let skin = source()?;
        let rgba = |pick: fn(material::Pixel) -> [f32; 4]| {
            pixels.iter().copied().map(pick).collect::<Vec<_>>()
        };
        material.upload(self.g, &rgba(|p| p.material))?;
        albedo.upload(self.g, &rgba(|p| p.albedo))?;
        old_direct.upload(self.g, &rgba(|p| p.old_direct))?;
        old_ambient.upload(self.g, &rgba(|p| p.old_ambient))?;
        skin.upload(self.g, &rgba(|p| p.skin))?;
        Ok(Source {
            owner: Rc::clone(&self.owner),
            geometry,
            material,
            albedo,
            old_direct,
            old_ambient,
            skin,
        })
    }
    pub fn observe(&self) -> R<producer::Observed> {
        self.producer.observe()
    }
}
impl Source<'_> {
    pub fn spoof_material_for_fixture(&mut self) {
        self.material.srv = self.albedo.srv.clone();
    }
    pub fn base(&self) -> &Tex {
        &self.geometry.current().original
    }
    pub fn has_image_predecessor(&self) -> bool {
        self.geometry.previous().is_some()
    }
    fn read_textures(&self) -> [&Tex; 8] {
        let geo = self.geometry.current();
        [
            &geo.original,
            &geo.depth,
            &geo.normal,
            &self.material,
            &self.albedo,
            &self.old_direct,
            &self.old_ambient,
            &self.skin,
        ]
    }
    pub fn observe(&self, g: &Gpu) -> R<SourceObserved> {
        read_input_pixels(g, self.read_textures())
    }
    fn inputs(&self, g: &Gpu) -> R<Inputs> {
        let stamp = self.geometry.frame().stamp;
        let [o, d, n, m, a, od, oa, skin] = self.read_textures();
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        Ok(Inputs {
            original: p(o, Role::Original)?,
            depth: p(d, Role::Depth)?,
            normal: p(n, Role::Normal)?,
            material: p(m, Role::Material)?,
            albedo: p(a, Role::Albedo)?,
            old_direct: p(od, Role::OldDirect)?,
            old_ambient: p(oa, Role::OldAmbient)?,
            skin: p(skin, Role::Skin)?,
        })
    }
}
fn read_input_pixels(g: &Gpu, textures: [&Tex; 8]) -> R<SourceObserved> {
    let [o, d, n, m, a, od, oa, skin] = textures;
    let base = g.floats(o)?;
    let depth = g.depth(d)?;
    let normal = g.floats(n)?;
    let material = g.floats(m)?;
    let albedo = g.floats(a)?;
    let old_direct = g.floats(od)?;
    let old_ambient = g.floats(oa)?;
    let skin = g.floats(skin)?;
    let len = base.len();
    if [
        depth.len(),
        normal.len(),
        material.len(),
        albedo.len(),
        old_direct.len(),
        old_ambient.len(),
        skin.len(),
    ]
    .into_iter()
    .any(|n| n != len)
    {
        return Err("actual material input inventory mismatch".into());
    }
    Ok((0..len)
        .map(|i| material::Pixel {
            base: base[i],
            depth: depth[i],
            normal: normal[i],
            material: material[i],
            albedo: albedo[i],
            old_direct: old_direct[i],
            old_ambient: old_ambient[i],
            skin: skin[i],
        })
        .collect())
}
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    shader: ID3D11ComputeShader,
    cb: ID3D11Buffer,
    output: Tex,
    direct: Tex,
    ambient: Tex,
    diagnostic: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, pack: &MaterialOwnedPack) -> R<Self> {
        let e = f.geometry.extent;
        Ok(Self {
            extent: e,
            generation: f.geometry.stamp.generation,
            shader: g.cs(&pack.material)?,
            cb: g.buffer(
                material::CONSTANT_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            output: Tex::new(g, e, Kind::Output, None)?,
            direct: Tex::new(g, e, Kind::Output, None)?,
            ambient: Tex::new(g, e, Kind::Output, None)?,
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
    pub direct: Image,
    pub ambient: Image,
    pub diagnostic: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a MaterialOwnedPack,
    resources: Option<Resources>,
    owner: Option<Rc<()>>,
    planner: Planner,
    dispatches: u64,
}
fn dispatch(
    g: &Gpu,
    shader: &ID3D11ComputeShader,
    cb: &ID3D11Buffer,
    reads: [Option<ID3D11ShaderResourceView>; 8],
    writes: [Option<ID3D11UnorderedAccessView>; 4],
    e: [u32; 2],
) {
    // SAFETY: private serialized owned context, verified exact view roles, clear all touched slots.
    unsafe {
        g.ctx.CSSetShader(shader, None);
        g.ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
        g.ctx.CSSetShaderResources(0, Some(&reads));
        g.ctx
            .CSSetUnorderedAccessViews(0, 4, Some(writes.as_ptr()), None);
        g.ctx.Dispatch(e[0].div_ceil(8), e[1].div_ceil(8), 1);
        let none = [None, None, None, None];
        g.ctx
            .CSSetUnorderedAccessViews(0, 4, Some(none.as_ptr()), None);
        g.ctx
            .CSSetShaderResources(0, Some(&[None, None, None, None, None, None, None, None]));
        g.ctx.CSSetConstantBuffers(0, Some(&[None]));
        g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: &'a MaterialOwnedPack) -> Self {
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
            return Err("retagged material geometry loan".into());
        }
        if self
            .owner
            .as_ref()
            .is_some_and(|p| !Rc::ptr_eq(p, &source.owner))
        {
            return Err("foreign material source owner".into());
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
                return Err("invalid actual material original view before owner admission".into());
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
            .map_err(|why| format!("material planner {why:?}"))?;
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
            .ok_or("no owned material resources")?;
        let [o, d, n, m, a, od, oa, skin] = source.read_textures();
        let v = |t: &Tex| t.evidence(g);
        material::validate_views(
            e,
            &[
                v(o)?,
                v(d)?,
                v(n)?,
                v(m)?,
                v(a)?,
                v(od)?,
                v(oa)?,
                v(skin)?,
                v(&r.output)?,
                v(&r.direct)?,
                v(&r.ambient)?,
                v(&r.diagnostic)?,
            ],
        )
        .map_err(|why| format!("material actual native binding roles {why:?}"))?;
        let wire = w.constants();
        let reads = [
            o.read_view()?,
            d.read_view()?,
            n.read_view()?,
            m.read_view()?,
            a.read_view()?,
            od.read_view()?,
            oa.read_view()?,
            skin.read_view()?,
        ];
        let writes = [
            r.output.write_view()?,
            r.direct.write_view()?,
            r.ambient.write_view()?,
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
            .ok_or("material dispatch counter overflow")?;
        self.planner
            .commit(w)
            .map_err(|why| format!("material commit {why:?}"))?;
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(w),
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let work = receipt.work.ok_or("no material observation for bypass")?;
        let r = self
            .resources
            .as_ref()
            .ok_or("material output unavailable")?;
        if self.planner.committed() != Some(work) || id(&receipt.texture)? != id(&r.output.tex)? {
            return Err("stale material observation cannot label overwritten scratch".into());
        }
        Ok(Observed {
            color: self.g.floats(&r.output)?,
            direct: self.g.floats(&r.direct)?,
            ambient: self.g.floats(&r.ambient)?,
            diagnostic: self.g.floats(&r.diagnostic)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self
            .resources
            .as_ref()
            .ok_or("no retained material output")?;
        for t in [&r.output, &r.direct, &r.ambient, &r.diagnostic] {
            unsafe {
                self.g.ctx.ClearUnorderedAccessViewFloat(
                    t.uav.as_ref().ok_or("no material UAV")?,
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
            .ok_or("no retained material output")?;
        for t in [&r.output, &r.direct, &r.ambient, &r.diagnostic] {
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
    /// Positive-conditioned direct native probes and one exact normal-incidence
    /// analytic D32/normal fixture; separate from accepted owner receipts.
    pub fn defence(&self, w: Work, image: &[material::Pixel]) -> R<()> {
        use material::Pixel;
        let g = self.g;
        let f = w.frame();
        let e = f.geometry.extent;
        let r = Resources::new(g, f, self.pack)?;
        let run = |wire: &[u8; material::CONSTANT_BYTES], pixels: &[Pixel]| -> R<Observed> {
            let bank = InputBank::new(g, e, pixels)?;
            direct_submit(g, &r, &bank, wire)
        };
        let wire = w.constants();
        let baseline = run(&wire, image)?;
        let at = |class| {
            baseline
                .diagnostic
                .iter()
                .position(|v| v[0] == class && v[3] == 1.)
                .ok_or("no direct positive material class")
        };
        let di = at(1.)?;
        let mi = at(2.)?;
        let si = at(3.)?;
        let ui = image
            .iter()
            .position(|p| p.material[0] == 0.)
            .ok_or("no unclassified source")?;
        for i in [di, mi, si] {
            if !baseline.color[i].into_iter().all(f32::is_finite)
                || baseline.color[i] == image[i].base
            {
                return Err("direct material positive witness vacuous".into());
            }
        }
        let unchanged = |out: &Observed, pixels: &[Pixel], i: usize| {
            out.color[i].map(f32::to_bits) == pixels[i].base.map(f32::to_bits)
                && out.diagnostic[i] == [0.; 4]
                && out.direct[i] == [0.; 4]
                && out.ambient[i] == [0.; 4]
        };
        for (index, value) in [
            (0, f32::NAN.to_bits()),
            (4, 2f32.to_bits()),
            (7, 0),
            (7, 1),
            (7, 0x80000001),
            (8, 0x80000001),
            (8, 9f32.to_bits()),
            (11, 1),
            (12, 1),
            (15, 0x80000001),
            (18, 1),
            (19, 1),
        ] {
            let mut bad = wire;
            bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            let out = run(&bad, image)?;
            if (0..image.len()).any(|i| !unchanged(&out, image, i)) {
                return Err(format!("invalid material wire {index}/{value:08x}").into());
            }
        }
        let mut bad_extent = wire;
        bad_extent[64..68].copy_from_slice(&(e[0] - 1).to_le_bytes());
        let out = run(&bad_extent, image)?;
        if [&out.color, &out.direct, &out.ambient, &out.diagnostic]
            .into_iter()
            .any(|a| a.iter().any(|v| *v != [7., 8., 9., 10.]))
        {
            return Err("wrong actual material extent touched scratch".into());
        }
        for mask in [
            [0., 0.5, 0., 1.],
            [3., 0.5, f32::from_bits(1), 1.],
            [3., 0.19, 0., 1.],
            [3., 0.5, 0., f32::from_bits(1)],
        ] {
            let mut p = image.to_vec();
            p[si].material = mask;
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, si) || out.color[mi] != baseline.color[mi] {
                return Err("invalid actual skin/material mask affected qualified source".into());
            }
        }
        let mut p = image.to_vec();
        p[mi].material[2] = 0.;
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, mi) {
            return Err("conductor with wrong metallic authority accepted".into());
        }
        let mut p = image.to_vec();
        p[di].skin[0] = f32::from_bits(1);
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, di) {
            return Err("non-skin material accepted hidden skin coefficient".into());
        }
        for skin in [
            [0.8, 0.5, 0.25, -f32::from_bits(1)],
            [1.01, 0.5, 0.25, 0.5],
            [0.8, 0.5, 0.25, f32::NAN],
        ] {
            let mut p = image.to_vec();
            p[si].skin = skin;
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, si) {
                return Err("malformed explicit skin profile accepted".into());
            }
        }
        let mut p = image.to_vec();
        p[si].albedo[1] = -f32::from_bits(1);
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, si) {
            return Err("malformed albedo accepted".into());
        }
        let mut p = image.to_vec();
        p[si].depth = 1.;
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, si) {
            return Err("known skin inferred across unknown native depth".into());
        }
        let mut p = image.to_vec();
        p[si].normal = [0.; 4];
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, si) {
            return Err("known skin inferred across invalid normal".into());
        }
        let mut p = image.to_vec();
        p[di].old_direct[0] = -f32::from_bits(1);
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, di) {
            return Err("negative subnormal prior source authorized".into());
        }
        // Raw magnitude exact sum check, not rounded large+tiny: first a real
        // positive classified material, then add a normal-min forbidden component.
        let mut p = image.to_vec();
        p[di].old_direct[0] = p[di].base[0];
        p[di].old_ambient[0] = 0.;
        let positive = run(&wire, &p)?;
        if positive.diagnostic[di][3] != 1. || positive.color[di] == p[di].base {
            return Err("raw sum positive control vacuous".into());
        }
        p[di].old_ambient[0] = f32::MIN_POSITIVE;
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, di) {
            return Err("rounded prior direct+ambient > source falsely authorized".into());
        }
        let mut p = image.to_vec();
        p[ui].base = [-0., f32::from_bits(1), 0., -0.];
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, ui) {
            return Err("unclassified source raw bits lost".into());
        }
        p[ui].base[0] = -f32::from_bits(1);
        let out = run(&wire, &p)?;
        if out.color[ui] != [0.; 4]
            || out.diagnostic[ui] != [0.; 4]
            || out.direct[ui] != [0.; 4]
            || out.ambient[ui] != [0.; 4]
        {
            return Err("invalid original not diagnostic zero".into());
        }
        let mut p = image.to_vec();
        for i in [di, mi, si] {
            p[i].base[3] = -0.;
        }
        let out = run(&wire, &p)?;
        for (i, class) in [(di, 1.), (mi, 2.), (si, 3.)] {
            if out.diagnostic[i][0] != class || out.color[i][3].to_bits() != (-0.0f32).to_bits() {
                return Err("active material lost raw alpha".into());
            }
        }
        if run(&wire, image)? != baseline {
            return Err("native material positive baseline did not restore".into());
        }
        // Real one-pixel normal-incidence texture, exact analytical front/back
        // GGX and separate skin budget on actual shader output.
        let mut f = f;
        f.geometry.extent = [1, 1];
        f.strength = 1.;
        f.light = material::Light {
            to_light: [0., 0., -1.],
            direct: [1.; 3],
            ambient: [0.5; 3],
        };
        let analytic = Resources::new(g, f, self.pack)?;
        let pi = std::f64::consts::PI;
        let d = 1. / (pi * 0.5f64.powi(4));
        for class in 1..=3 {
            let p = Pixel {
                base: [0.5, 0.75, 1., 0.5],
                depth: 0.75,
                normal: [0., 0., -1., 1.],
                material: [class as f32, 0.5, if class == 2 { 1. } else { 0. }, 1.],
                albedo: [0.5, 0.6, 0.7, 0.],
                old_direct: [0.125, 0.125, 0.25, 0.],
                old_ambient: [0.125, 0.25, 0.25, 0.],
                skin: if class == 3 {
                    [0.8, 0.5, 0.25, 0.5]
                } else {
                    [0.; 4]
                },
            };
            let bank = InputBank::new(g, [1, 1], &[p])?;
            for facing in [1., -1.] {
                f.light.to_light = [0., 0., -facing];
                let inputs = bank.inputs(g, f.geometry.stamp)?;
                let Action::Apply(w) = Planner::default()
                    .plan(true, f, Some(inputs))
                    .map_err(|why| format!("{why:?}"))?
                else {
                    return Err("native analytic authority unexpectedly bypassed".into());
                };
                let out = direct_submit(g, &analytic, &bank, &w.constants())?;
                if out.diagnostic[0][0] != class as f32
                    || out.diagnostic[0][1] != facing
                    || !out.diagnostic[0][2].is_finite()
                    || (out.diagnostic[0][2] - 1.).abs() > 1e-6
                    || out.diagnostic[0][3] != 1.
                    || out.color[0][3] != 0.5
                {
                    return Err("actual analytic class/facing/alpha".into());
                }
                for k in 0..3 {
                    let a = f64::from(p.albedo[k]);
                    let f0 = if class == 2 { a } else { 0.04 };
                    let coat = if class == 3 {
                        0.5 + 0.25 * f64::from(p.skin[k])
                    } else {
                        1.
                    };
                    let diffuse = if class == 2 {
                        0.
                    } else {
                        (1. - f0) * a / pi * coat
                    };
                    let expected = if facing > 0. {
                        diffuse + d * f0 / 4.
                    } else if class == 3 {
                        0.96 * a / pi * 0.25 * f64::from(p.skin[k])
                    } else {
                        0.
                    };
                    let direct = f64::from(out.direct[0][k]);
                    let ambient = f64::from(out.ambient[0][k]);
                    if !direct.is_finite()
                        || !ambient.is_finite()
                        || (direct - expected).abs() > 0.00015
                        || (ambient - diffuse * 0.5).abs() > 0.00015
                    {
                        return Err("actual normal-incidence GGX/skin energy mismatch".into());
                    }
                }
            }
        }
        Ok(())
    }
}
struct InputBank {
    textures: [Tex; 8],
}
impl InputBank {
    fn new(g: &Gpu, e: [u32; 2], pixels: &[material::Pixel]) -> R<Self> {
        use material::Pixel;
        let rgba = |pick: fn(Pixel) -> [f32; 4]| -> R<Tex> {
            let t = Tex::new(g, e, Kind::Input, None)?;
            let data: Image = pixels.iter().copied().map(pick).collect();
            t.upload(g, &data)?;
            Ok(t)
        };
        let bytes: Vec<_> = pixels
            .iter()
            .copied()
            .flat_map(|x| x.depth.to_le_bytes())
            .collect();
        let textures = [
            rgba(|p| p.base)?,
            Tex::new(g, e, Kind::Depth, Some(&bytes))?,
            rgba(|p| p.normal)?,
            rgba(|p| p.material)?,
            rgba(|p| p.albedo)?,
            rgba(|p| p.old_direct)?,
            rgba(|p| p.old_ambient)?,
            rgba(|p| p.skin)?,
        ];
        let bitwise = |p: Pixel| {
            [
                p.base,
                p.normal,
                p.material,
                p.albedo,
                p.old_direct,
                p.old_ambient,
                p.skin,
                [p.depth, 0., 0., 0.],
            ]
            .map(|v| v.map(f32::to_bits))
        };
        let actual = read_input_pixels(g, textures.each_ref())?;
        if actual.len() != pixels.len()
            || actual
                .into_iter()
                .zip(pixels.iter().copied())
                .any(|(a, b)| bitwise(a) != bitwise(b))
        {
            return Err("actual native material direct input upload mismatch".into());
        }
        Ok(Self { textures })
    }
    fn inputs(&self, g: &Gpu, stamp: gge_shader_pack::ao::Stamp) -> R<Inputs> {
        let [o, d, n, m, a, od, oa, skin] = self.textures.each_ref();
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        Ok(Inputs {
            original: p(o, Role::Original)?,
            depth: p(d, Role::Depth)?,
            normal: p(n, Role::Normal)?,
            material: p(m, Role::Material)?,
            albedo: p(a, Role::Albedo)?,
            old_direct: p(od, Role::OldDirect)?,
            old_ambient: p(oa, Role::OldAmbient)?,
            skin: p(skin, Role::Skin)?,
        })
    }
}
fn direct_submit(
    g: &Gpu,
    r: &Resources,
    bank: &InputBank,
    wire: &[u8; material::CONSTANT_BYTES],
) -> R<Observed> {
    let [o, d, n, m, a, od, oa, skin] = bank.textures.each_ref();
    let v = |t: &Tex| t.evidence(g);
    material::validate_views(
        r.extent,
        &[
            v(o)?,
            v(d)?,
            v(n)?,
            v(m)?,
            v(a)?,
            v(od)?,
            v(oa)?,
            v(skin)?,
            v(&r.output)?,
            v(&r.direct)?,
            v(&r.ambient)?,
            v(&r.diagnostic)?,
        ],
    )
    .map_err(|why| format!("{why:?}"))?;
    unsafe {
        g.ctx
            .UpdateSubresource(&r.cb, 0, None, wire.as_ptr().cast(), 0, 0);
        for t in [&r.output, &r.direct, &r.ambient, &r.diagnostic] {
            g.ctx
                .ClearUnorderedAccessViewFloat(t.uav.as_ref().unwrap(), &[7., 8., 9., 10.]);
        }
    }
    dispatch(
        g,
        &r.shader,
        &r.cb,
        [
            o.read_view()?,
            d.read_view()?,
            n.read_view()?,
            m.read_view()?,
            a.read_view()?,
            od.read_view()?,
            oa.read_view()?,
            skin.read_view()?,
        ],
        [
            r.output.write_view()?,
            r.direct.write_view()?,
            r.ambient.write_view()?,
            r.diagnostic.write_view()?,
        ],
        r.extent,
    );
    g.device_ok()?;
    Ok(Observed {
        color: g.floats(&r.output)?,
        direct: g.floats(&r.direct)?,
        ambient: g.floats(&r.ambient)?,
        diagnostic: g.floats(&r.diagnostic)?,
    })
}
