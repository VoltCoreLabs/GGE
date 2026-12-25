//! Private actual native source provider with authoritative owner token, and transactional
//! water planner commit only after successful native submission. No external game input.
use super::{
    chart,
    gpu::{Gpu, Image, Kind, R, Tex, id},
    producer,
};
use gge_shader_pack::{
    SurfaceMotionPack, WaterOwnedPack,
    water::{self, Action, Frame, Inputs, Planner, Proven, Role, Work},
};
use std::rc::Rc;
use windows::Win32::Graphics::Direct3D11::*;
/// Source-side explicit owned chart; not optional effect scratch. A private Rc
/// token binds the water timeline to this actual provider, even across a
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
    surface_depth: Tex,
    surface_normal: Tex,
    material: Tex,
    diffuse: Tex,
}
pub(super) type SourceObserved = Vec<water::Pixel>;
/// The independent source chart classifies the explicit front patch and land.
/// Where no front water exists, copy exact actual current native D32 and
/// original/normal readback, never a rounded analytic substitute.
pub(super) fn qualified_chart(
    f: gge_shader_pack::ao::Frame,
    native: &producer::Observed,
) -> SourceObserved {
    let mut image = chart::chart(f);
    for (i, p) in image.iter_mut().enumerate() {
        p.back_depth = native.depth[i];
        p.back_normal = native.normal[i];
        p.back_color = native.original[i];
        if p.material[0] != 3. {
            p.depth = p.back_depth;
            p.normal = p.back_normal;
            p.original = p.back_color;
        } else {
            p.original[3] = p.back_color[3];
        }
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
        let pixels = qualified_chart(f, &self.producer.observe()?);
        let source = || Tex::new(self.g, f.extent, Kind::Input, None);
        let original = source()?;
        let surface_normal = source()?;
        let material = source()?;
        let diffuse = source()?;
        let bytes: Vec<_> = pixels.iter().flat_map(|x| x.depth.to_le_bytes()).collect();
        let surface_depth = Tex::new(self.g, f.extent, Kind::Depth, Some(&bytes))?;
        let rgba =
            |f: fn(water::Pixel) -> [f32; 4]| pixels.iter().copied().map(f).collect::<Vec<_>>();
        original.upload(self.g, &rgba(|p| p.original))?;
        surface_normal.upload(self.g, &rgba(|p| p.normal))?;
        material.upload(self.g, &rgba(|p| p.material))?;
        diffuse.upload(self.g, &rgba(|p| p.diffuse))?;
        Ok(Source {
            owner: Rc::clone(&self.owner),
            geometry,
            original,
            surface_depth,
            surface_normal,
            material,
            diffuse,
        })
    }
    pub fn observe(&self) -> R<producer::Observed> {
        self.producer.observe()
    }
}
impl Source<'_> {
    pub fn spoof_material_for_fixture(&mut self) {
        self.material.srv = self.diffuse.srv.clone();
    }
    pub fn has_image_predecessor(&self) -> bool {
        self.geometry.previous().is_some()
    }
    pub fn base(&self) -> &Tex {
        &self.original
    }
    fn read_textures(&self) -> [&Tex; 8] {
        let geo = self.geometry.current();
        [
            &self.original,
            &self.surface_depth,
            &self.surface_normal,
            &self.material,
            &self.diffuse,
            &geo.depth,
            &geo.normal,
            &geo.original,
        ]
    }
    pub fn observe(&self, g: &Gpu) -> R<SourceObserved> {
        let [
            original,
            depth,
            normal,
            material,
            diffuse,
            back_depth,
            back_normal,
            back_color,
        ] = self.read_textures();
        read_input_pixels(
            g,
            [
                original,
                depth,
                normal,
                material,
                diffuse,
                back_depth,
                back_normal,
                back_color,
            ],
        )
    }
    fn inputs(&self, g: &Gpu) -> R<Inputs> {
        let stamp = self.geometry.frame().stamp;
        let [o, d, n, m, a, bd, bn, bc] = self.read_textures();
        let p = |t: &Tex, role: Role| t.evidence(g).map(|view| Proven { stamp, role, view });
        Ok(Inputs {
            original: p(o, Role::Original)?,
            surface_depth: p(d, Role::SurfaceDepth)?,
            surface_normal: p(n, Role::SurfaceNormal)?,
            material: p(m, Role::Material)?,
            diffuse: p(a, Role::Diffuse)?,
            background_depth: p(bd, Role::BackgroundDepth)?,
            background_normal: p(bn, Role::BackgroundNormal)?,
            background_color: p(bc, Role::BackgroundColor)?,
        })
    }
}
fn read_input_pixels(g: &Gpu, textures: [&Tex; 8]) -> R<SourceObserved> {
    let [o, d, n, m, a, bd, bn, bc] = textures;
    let original = g.floats(o)?;
    let depth = g.depth(d)?;
    let normal = g.floats(n)?;
    let material = g.floats(m)?;
    let diffuse = g.floats(a)?;
    let back_depth = g.depth(bd)?;
    let back_normal = g.floats(bn)?;
    let back_color = g.floats(bc)?;
    let len = original.len();
    if [
        depth.len(),
        normal.len(),
        material.len(),
        diffuse.len(),
        back_depth.len(),
        back_normal.len(),
        back_color.len(),
    ]
    .into_iter()
    .any(|n| n != len)
    {
        return Err("actual water input inventory mismatch".into());
    }
    Ok((0..len)
        .map(|i| water::Pixel {
            original: original[i],
            depth: depth[i],
            normal: normal[i],
            material: material[i],
            diffuse: diffuse[i],
            back_depth: back_depth[i],
            back_normal: back_normal[i],
            back_color: back_color[i],
        })
        .collect())
}
struct Resources {
    extent: [u32; 2],
    generation: std::num::NonZeroU64,
    shader: ID3D11ComputeShader,
    cb: ID3D11Buffer,
    output: Tex,
    reflection: Tex,
    transmission: Tex,
    diagnostic: Tex,
}
impl Resources {
    fn new(g: &Gpu, f: Frame, pack: &WaterOwnedPack) -> R<Self> {
        let e = f.weather.geometry.extent;
        Ok(Self {
            extent: e,
            generation: f.weather.geometry.stamp.generation,
            shader: g.cs(&pack.water)?,
            cb: g.buffer(
                water::CONSTANT_BYTES as u32,
                D3D11_BIND_CONSTANT_BUFFER,
                None,
            )?,
            output: Tex::new(g, e, Kind::Output, None)?,
            reflection: Tex::new(g, e, Kind::Output, None)?,
            transmission: Tex::new(g, e, Kind::Output, None)?,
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
    pub reflection: Image,
    pub transmission: Image,
    pub diagnostic: Image,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: &'a WaterOwnedPack,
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
    pub fn new(g: &'a Gpu, pack: &'a WaterOwnedPack) -> Self {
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
            return Err("retagged water geometry loan".into());
        }
        if self
            .owner
            .as_ref()
            .is_some_and(|p| !Rc::ptr_eq(p, &source.owner))
        {
            return Err("foreign water source owner".into());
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
                return Err("invalid actual water original view before owner admission".into());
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
            .map_err(|why| format!("water planner {why:?}"))?;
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
        let r = self.resources.as_ref().ok_or("no owned water resources")?;
        let [o, d, n, m, a, bd, bn, bc] = source.read_textures();
        let v = |t: &Tex| t.evidence(g);
        water::validate_views(
            e,
            &[
                v(o)?,
                v(d)?,
                v(n)?,
                v(m)?,
                v(a)?,
                v(bd)?,
                v(bn)?,
                v(bc)?,
                v(&r.output)?,
                v(&r.reflection)?,
                v(&r.transmission)?,
                v(&r.diagnostic)?,
            ],
        )
        .map_err(|why| format!("water actual native binding roles {why:?}"))?;
        let wire = w.constants();
        let reads = [
            o.read_view()?,
            d.read_view()?,
            n.read_view()?,
            m.read_view()?,
            a.read_view()?,
            bd.read_view()?,
            bn.read_view()?,
            bc.read_view()?,
        ];
        let writes = [
            r.output.write_view()?,
            r.reflection.write_view()?,
            r.transmission.write_view()?,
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
            .ok_or("water dispatch counter overflow")?;
        self.planner
            .commit(w)
            .map_err(|why| format!("water commit {why:?}"))?;
        Ok(Receipt {
            texture: r.output.tex.clone(),
            work: Some(w),
        })
    }
    pub fn observe(&self, receipt: &Receipt) -> R<Observed> {
        let work = receipt.work.ok_or("no water observation for bypass")?;
        let r = self.resources.as_ref().ok_or("water output unavailable")?;
        if self.planner.committed() != Some(work) || id(&receipt.texture)? != id(&r.output.tex)? {
            return Err("stale water observation cannot label overwritten scratch".into());
        }
        Ok(Observed {
            color: self.g.floats(&r.output)?,
            reflection: self.g.floats(&r.reflection)?,
            transmission: self.g.floats(&r.transmission)?,
            diagnostic: self.g.floats(&r.diagnostic)?,
        })
    }
    pub fn sentinel(&self) -> R<()> {
        let r = self.resources.as_ref().ok_or("no retained water output")?;
        for t in [&r.output, &r.reflection, &r.transmission, &r.diagnostic] {
            unsafe {
                self.g.ctx.ClearUnorderedAccessViewFloat(
                    t.uav.as_ref().ok_or("no water UAV")?,
                    &[17., 18., 19., 0.25],
                );
            }
        }
        Ok(())
    }
    pub fn sentinel_retained(&self) -> R<bool> {
        let r = self.resources.as_ref().ok_or("no retained water output")?;
        for t in [&r.output, &r.reflection, &r.transmission, &r.diagnostic] {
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
    /// Positive-conditioned direct native probes, separate scratch and no
    /// accepted frame receipt. Actual input texels come from native source
    /// observation; deliberately malformed variants are newly uploaded.
    pub fn defence(&self, w: Work, image: &[water::Pixel]) -> R<()> {
        use water::Pixel;
        let g = self.g;
        let f = w.frame();
        let e = f.weather.geometry.extent;
        let r = Resources::new(g, f, self.pack)?;
        let run = |wire: &[u8; water::CONSTANT_BYTES], pixels: &[Pixel]| -> R<Observed> {
            let rgba = |pick: fn(Pixel) -> [f32; 4]| -> R<Tex> {
                let t = Tex::new(g, e, Kind::Input, None)?;
                let data: Image = pixels.iter().copied().map(pick).collect();
                t.upload(g, &data)?;
                Ok(t)
            };
            let depth = |pick: fn(Pixel) -> f32| -> R<Tex> {
                let bytes: Vec<_> = pixels
                    .iter()
                    .copied()
                    .flat_map(|x| pick(x).to_le_bytes())
                    .collect();
                Tex::new(g, e, Kind::Depth, Some(&bytes))
            };
            let o = rgba(|p| p.original)?;
            let d = depth(|p| p.depth)?;
            let n = rgba(|p| p.normal)?;
            let m = rgba(|p| p.material)?;
            let a = rgba(|p| p.diffuse)?;
            let bd = depth(|p| p.back_depth)?;
            let bn = rgba(|p| p.back_normal)?;
            let bc = rgba(|p| p.back_color)?;
            let v = |t: &Tex| t.evidence(g);
            water::validate_views(
                e,
                &[
                    v(&o)?,
                    v(&d)?,
                    v(&n)?,
                    v(&m)?,
                    v(&a)?,
                    v(&bd)?,
                    v(&bn)?,
                    v(&bc)?,
                    v(&r.output)?,
                    v(&r.reflection)?,
                    v(&r.transmission)?,
                    v(&r.diagnostic)?,
                ],
            )
            .map_err(|why| format!("{why:?}"))?;
            // Actual native readback of source arrays, including uploaded depth.
            // Compare raw bits rather than floats (malformed NaN is intentional).
            let bitwise = |p: Pixel| {
                [
                    p.original,
                    p.normal,
                    p.material,
                    p.diffuse,
                    p.back_normal,
                    p.back_color,
                    [p.depth, p.back_depth, 0., 0.],
                ]
                .map(|v| v.map(f32::to_bits))
            };
            let actual = read_input_pixels(g, [&o, &d, &n, &m, &a, &bd, &bn, &bc])?;
            if actual.len() != pixels.len()
                || actual
                    .into_iter()
                    .zip(pixels.iter().copied())
                    .any(|(a, b)| bitwise(a) != bitwise(b))
            {
                return Err("actual direct water source upload mismatch".into());
            }
            unsafe {
                g.ctx
                    .UpdateSubresource(&r.cb, 0, None, wire.as_ptr().cast(), 0, 0);
                for t in [&r.output, &r.reflection, &r.transmission, &r.diagnostic] {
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
                    bd.read_view()?,
                    bn.read_view()?,
                    bc.read_view()?,
                ],
                [
                    r.output.write_view()?,
                    r.reflection.write_view()?,
                    r.transmission.write_view()?,
                    r.diagnostic.write_view()?,
                ],
                e,
            );
            g.device_ok()?;
            Ok(Observed {
                color: g.floats(&r.output)?,
                reflection: g.floats(&r.reflection)?,
                transmission: g.floats(&r.transmission)?,
                diagnostic: g.floats(&r.diagnostic)?,
            })
        };
        let wire = w.constants();
        let baseline = run(&wire, image)?;
        let wi = baseline
            .diagnostic
            .iter()
            .position(|x| x[0] == 3. && x[3] == 1.)
            .ok_or("no direct positive water")?;
        let li = baseline
            .diagnostic
            .iter()
            .position(|x| x[0] == 2. && x[3] == 1.)
            .ok_or("no direct positive wettable")?;
        let di = image
            .iter()
            .position(|p| p.material[0] == 1.)
            .ok_or("no direct dry")?;
        let hit = |v: [f32; 4]| (v[1] as u32 * e[0] + v[0] as u32) as usize;
        let ri = hit(baseline.reflection[wi]);
        let ti = hit(baseline.transmission[wi]);
        if !baseline.color[wi]
            .into_iter()
            .chain(baseline.color[li])
            .all(f32::is_finite)
            || baseline.color[wi] == image[wi].original
            || baseline.color[li] == image[li].original
        {
            return Err("direct positive water/wetness vacuous".into());
        }
        let unchanged = |out: &Observed, pixels: &[Pixel], i: usize| {
            out.color[i].map(f32::to_bits) == pixels[i].original.map(f32::to_bits)
                && out.diagnostic[i] == [0.; 4]
                && out.reflection[i] == [0.; 4]
                && out.transmission[i] == [0.; 4]
        };
        for (index, value) in [
            (0, f32::NAN.to_bits()),
            (4, 17f32.to_bits()),
            (5, 0.01f32.to_bits()),
            (6, 1),
            (7, 0x80000001),
            (8, 0x80000001),
            (11, 1),
            (12, 2f32.to_bits()),
            (15, 1),
            (16, 0x80000001),
            (19, 1),
            (22, 17),
            (23, 4),
        ] {
            let mut bad = wire;
            bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            let out = run(&bad, image)?;
            if (0..image.len()).any(|i| !unchanged(&out, image, i)) {
                return Err(
                    format!("malformed direct owned water wire {index}/{value:08x}").into(),
                );
            }
        }
        let mut wrong_extent = wire;
        wrong_extent[80..84].copy_from_slice(&(e[0] - 1).to_le_bytes());
        let bad = run(&wrong_extent, image)?;
        if [
            &bad.color,
            &bad.reflection,
            &bad.transmission,
            &bad.diagnostic,
        ]
        .into_iter()
        .any(|a| a.iter().any(|x| *x != [7., 8., 9., 10.]))
        {
            return Err("wrong actual water extent touched scratch".into());
        }
        for mask in [
            [0., 0., 0., 1.],
            [3., f32::from_bits(1), 0., 1.],
            [3., 0., -f32::from_bits(1), 1.],
            [3., 0., 0., f32::from_bits(1)],
        ] {
            let mut p = image.to_vec();
            p[wi].material = mask;
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, wi) || out.color[li] != baseline.color[li] {
                return Err("malformed owned water mask changed original/crossed land".into());
            }
        }
        let mut p = image.to_vec();
        p[wi].depth = p[wi].back_depth;
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, wi) {
            return Err("water front not closer accepted".into());
        }
        for q in [ri, ti] {
            let mut p = image.to_vec();
            p[q].back_normal = [0.; 4];
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, wi) {
                return Err("unknown actual reflected/transmitted normal produced water".into());
            }
            let mut p = image.to_vec();
            p[q].back_depth = 1.;
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, wi) {
                return Err("unknown native background fabricated ray/sky".into());
            }
            let mut p = image.to_vec();
            p[q].back_color[1] = f32::NAN;
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, wi) {
                return Err("nonfinite hit radiance accepted".into());
            }
        }
        for d in [
            [image[li].original[0] + 1., 0., 0., 0.],
            [-f32::from_bits(1), 0.25, 0.25, 0.],
            [0.25, 0.25, 0.25, f32::from_bits(1)],
        ] {
            let mut p = image.to_vec();
            p[li].diffuse = d;
            let out = run(&wire, &p)?;
            if !unchanged(&out, &p, li) {
                return Err("invalid diffuse authority altered other original lanes".into());
            }
        }
        let mut p = image.to_vec();
        p[li].original[0] = 0.;
        p[li].back_color[0] = 0.;
        p[li].diffuse[0] = 0.;
        let positive = run(&wire, &p)?;
        if positive.diagnostic[li][0] != 2. || positive.color[li] == p[li].original {
            return Err("raw magnitude land positive control vacuous".into());
        }
        p[li].diffuse[0] = f32::from_bits(1);
        let bad = run(&wire, &p)?;
        if !unchanged(&bad, &p, li) {
            return Err("positive subnormal diffuse beyond raw zero base accepted".into());
        }
        let mut p = image.to_vec();
        p[li].back_color[0] += 0.125;
        let bad = run(&wire, &p)?;
        if !unchanged(&bad, &p, li) {
            return Err("unqualified wettable background color accepted".into());
        }
        let mut p = image.to_vec();
        p[di].original = [-0., f32::from_bits(1), 0., -0.];
        let out = run(&wire, &p)?;
        if !unchanged(&out, &p, di) {
            return Err("ordinary dry lane lost original raw bits".into());
        }
        p[di].original[0] = -f32::from_bits(1);
        let out = run(&wire, &p)?;
        if out.color[di] != [0.; 4] || out.diagnostic[di] != [0.; 4] {
            return Err("malformed original did not yield diagnostic zero".into());
        }
        // Alpha remains the original raw metadata even on the two genuinely
        // active lanes; signed zero is not inferred as transparency.
        let mut p = image.to_vec();
        p[wi].original[3] = -0.;
        p[li].original[3] = -0.;
        p[li].back_color[3] = -0.;
        let out = run(&wire, &p)?;
        if out.diagnostic[wi][0] != 3.
            || out.diagnostic[li][0] != 2.
            || out.color[wi][3].to_bits() != (-0.0f32).to_bits()
            || out.color[li][3].to_bits() != (-0.0f32).to_bits()
        {
            return Err("active native water/wetness changed original raw alpha".into());
        }
        if run(&wire, image)? != baseline {
            return Err("native water direct positive baseline did not restore".into());
        }
        Ok(())
    }
}
