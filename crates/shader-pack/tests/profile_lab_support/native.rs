//! Native owned paired profile experiment. Call only after the actual fixture's
//! native current-frame resource checks and independent all-pixel oracle.
use super::policy::{Effect, Plan, Profile};
use crate::visual_evidence::codec;
#[path = "capture.rs"]
mod capture;
#[path = "capture_codec.rs"]
mod capture_codec;
use crate::{
    gpu::{Gpu, R, id},
    producer,
};
use gge_shader_pack::{ao, sha256_hex};
use serde_json::{Value, json};
use std::io::Write;
use windows::{
    Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    core::Interface,
};

/// Exact actual input bytes with distinct fixed role boundaries; geometry
/// counters/camera/clock are owner frame authority, never guessed from pixels.
/// Kept in memory for byte-for-byte matched comparison across all profiles.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Inputs {
    extent: [u32; 2],
    stamp: [u64; 3],
    clock: u64,
    cut: bool,
    origin: [u32; 3],
    projection: [u32; 4],
    bytes: Vec<u8>,
}
fn raw(p: &[[f32; 4]]) -> Vec<u8> {
    p.iter()
        .flatten()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .collect()
}
impl Inputs {
    pub fn from_geometry(f: ao::Frame, src: &producer::Observed) -> R<Self> {
        f.validate()
            .map_err(|why| format!("profile actual frame {why:?}"))?;
        let mut bytes = Vec::new();
        for v in [
            f.stamp.generation.get(),
            f.stamp.frame.get(),
            f.stamp.submission.get(),
            f.clock_ns,
            u64::from(f.camera_cut),
        ] {
            bytes.extend(v.to_le_bytes());
        }
        for v in f.extent {
            bytes.extend(v.to_le_bytes());
        }
        for v in f.origin.into_iter().chain([
            f.projection.near,
            f.projection.far,
            f.projection.tan_half_fov[0],
            f.projection.tan_half_fov[1],
        ]) {
            bytes.extend(v.to_bits().to_le_bytes());
        }
        let mut out = Self {
            extent: f.extent,
            stamp: [
                f.stamp.generation.get(),
                f.stamp.frame.get(),
                f.stamp.submission.get(),
            ],
            clock: f.clock_ns,
            cut: f.camera_cut,
            origin: f.origin.map(f32::to_bits),
            projection: [
                f.projection.near,
                f.projection.far,
                f.projection.tan_half_fov[0],
                f.projection.tan_half_fov[1],
            ]
            .map(f32::to_bits),
            bytes,
        };
        out.scalar("depth", &src.depth)?;
        out.rgba("normal", &src.normal)?;
        out.rgba("motion", &src.motion)?;
        out.rgba("geometry-original", &src.original)?;
        out.rgba("ambient", &src.ambient)?;
        Ok(out)
    }
    fn add(&mut self, role: &str, width: usize, count: usize, bytes: &[u8]) -> R<()> {
        if role.is_empty()
            || role.len() > 64
            || !role.bytes().all(|v| v.is_ascii_lowercase() || v == b'-')
            || count != (self.extent[0] * self.extent[1]) as usize
            || bytes.len() != count * width
            || self.bytes.len() + bytes.len() > 4 * 1024 * 1024
        {
            return Err("bounded actual profile source inventory mismatch".into());
        }
        self.bytes.extend((role.len() as u32).to_le_bytes());
        self.bytes.extend(role.as_bytes());
        self.bytes.extend((width as u32).to_le_bytes());
        self.bytes.extend((count as u32).to_le_bytes());
        self.bytes.extend(bytes);
        Ok(())
    }
    pub fn scalar(&mut self, role: &str, p: &[f32]) -> R<()> {
        if p.iter().any(|v| !v.is_finite()) {
            return Err("invalid actual scalar profile source".into());
        }
        let bytes: Vec<_> = p.iter().flat_map(|v| v.to_bits().to_le_bytes()).collect();
        self.add(role, 4, p.len(), &bytes)
    }
    pub fn rgba(&mut self, role: &str, p: &[[f32; 4]]) -> R<()> {
        if p.iter().flatten().any(|v| !v.is_finite()) {
            return Err("invalid actual rgba profile source".into());
        }
        self.add(role, 16, p.len(), &raw(p))
    }
}
pub(crate) struct Sample<'a> {
    pub source: Inputs,
    pub original: &'a [[f32; 4]],
    pub output: &'a [[f32; 4]],
    pub wire: &'a [u8],
    pub extra_wire: Option<&'a [u8]>,
    pub dispatches: u64,
}
fn nonprofile_wires(
    effect: Effect,
    wire: &[u8],
    extra: Option<&[u8]>,
) -> (Vec<u8>, Option<Vec<u8>>) {
    let offsets: &[usize] = match effect {
        Effect::Ao => &[6, 10, 11],
        Effect::Ssr => &[6, 10],
        Effect::Diffuse => &[6, 7, 10, 11],
        Effect::Contact => &[7, 14],
        Effect::Fog => &[8, 30],
        Effect::Water => &[6, 7, 22],
        Effect::Material => &[7],
        Effect::Weather => &[],
        Effect::CloudShadow => &[30],
        Effect::HdrPost | Effect::CloudVolume => &[],
    };
    let mut wire = wire.to_vec();
    for &i in offsets {
        wire[i * 4..i * 4 + 4].fill(0);
    }
    let mut extra = extra.map(<[u8]>::to_vec);
    if effect == Effect::CloudShadow {
        extra.as_mut().expect("checked receiver wire")[16..20].fill(0);
    }
    (wire, extra)
}
#[derive(Clone)]
struct FrameRow {
    input: Inputs,
    original: Vec<u8>,
    output: Vec<u8>,
    wire: Vec<u8>,
    extra: Option<Vec<u8>>,
    dispatches: u64,
    changed: usize,
}
#[derive(Clone)]
pub(crate) struct Run {
    profile: Profile,
    effect: Effect,
    plan: Plan,
    frames: Vec<FrameRow>,
}
fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap())
}
fn exact_controls(effect: Effect, plan: Plan, b: &[u8], extra: Option<&[u8]>) -> bool {
    let primary = plan.primary.map(f32::to_bits);
    let secondary = plan.secondary.map(f32::to_bits);
    let bound = plan.bound;
    let kernel = match bound.kernel_taps {
        8 => [4, 2],
        16 => [8, 2],
        32 => [8, 4],
        _ => [0, 0],
    };
    let temporal = matches!(
        effect,
        Effect::Ao | Effect::Ssr | Effect::Diffuse | Effect::Contact
    );
    let extra_ok = if temporal {
        extra.is_some_and(|v| v.len() == 64)
    } else if effect == Effect::CloudShadow {
        extra.is_some_and(|v| v.len() == 32 && primary == Some(word(v, 4)))
    } else {
        extra.is_none()
    };
    extra_ok
        && match effect {
            Effect::Ao => {
                b.len() == 48 && primary == Some(word(b, 6)) && [word(b, 10), word(b, 11)] == kernel
            }
            Effect::Ssr => {
                b.len() == 48
                    && primary == Some(word(b, 6))
                    && word(b, 10) == bound.march_steps_per_ray
                    && word(b, 11) == bound.refinements_per_ray
            }
            Effect::Diffuse => {
                b.len() == 48
                    && primary == Some(word(b, 6))
                    && secondary == Some(word(b, 7))
                    && [word(b, 10), word(b, 11)] == kernel
            }
            Effect::Contact => {
                b.len() == 64
                    && primary == Some(word(b, 7))
                    && word(b, 14) == bound.march_steps_per_ray
                    && word(b, 15) == bound.refinements_per_ray
            }
            // Effective density/wetness depend on the exact known weather timeline;
            // fixture checks raw requested profile settings via actual Work.frame.
            Effect::Fog => b.len() == 128 && word(b, 30) == bound.march_steps_per_ray,
            Effect::Water => {
                b.len() == 96
                    && word(b, 22) == bound.march_steps_per_ray
                    && word(b, 23) == bound.refinements_per_ray
            }
            Effect::Material => b.len() == 80 && primary == Some(word(b, 7)),
            Effect::Weather => b.len() == 64 && plan.primary.is_none(),
            Effect::CloudShadow => b.len() == 144 && word(b, 30) == bound.march_steps_per_ray,
            Effect::HdrPost | Effect::CloudVolume => false,
        }
}
fn words<const N: usize>(b: &[u8], offset: usize, expected: [u32; N]) -> bool {
    expected
        .into_iter()
        .enumerate()
        .all(|(i, x)| word(b, offset + i) == x)
}
fn geometry_matches(effect: Effect, s: &Sample<'_>, previous: Option<&Inputs>) -> bool {
    let source = &s.source;
    let b = s.wire;
    let temporal = matches!(
        effect,
        Effect::Ao | Effect::Ssr | Effect::Diffuse | Effect::Contact
    );
    let extent = match effect {
        Effect::Ao | Effect::Ssr | Effect::Diffuse => 8,
        Effect::Contact | Effect::Weather => 12,
        Effect::Material => 16,
        Effect::Water => 20,
        Effect::Fog | Effect::CloudShadow => 28,
        _ => return false,
    };
    if !words(b, extent, source.extent) {
        return false;
    }
    if let Some(p) = previous
        && (p.stamp[0] != source.stamp[0]
            || p.stamp[2].checked_add(1) != Some(source.stamp[2])
            || source.stamp[1] < p.stamp[1]
            || source.clock < p.clock
            || source.extent != p.extent
            || source.cut)
    {
        return false;
    }
    let current = match effect {
        Effect::Weather => true,
        Effect::CloudShadow => {
            words(
                s.extra_wire.expect("validated shadow wire"),
                0,
                source.projection,
            ) && words(b, 0, source.origin)
                && word(b, 3) == ((source.clock as f64 / 1e9) as f32).to_bits()
        }
        Effect::Fog => words(b, 0, source.projection) && words(b, 4, source.origin),
        _ => words(b, 0, source.projection),
    };
    if !current {
        return false;
    }
    if temporal {
        let p = previous.unwrap_or(source);
        let b = s.extra_wire.expect("validated temporal wire");
        let project = if effect == Effect::Ao {
            p.projection
        } else {
            source.projection
        };
        p.projection == source.projection
            && words(b, 0, project)
            && words(b, 4, source.origin)
            && words(b, 8, p.origin)
            && words(b, 12, source.extent)
            && word(b, 14) == u32::from(previous.is_some())
    } else {
        true
    }
}
fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(b.len() * 2);
    for v in b {
        write!(&mut out, "{v:02x}").expect("memory hex");
    }
    out
}
impl Run {
    pub fn new(profile: Profile, effect: Effect) -> R<Self> {
        Ok(Self {
            profile,
            effect,
            plan: profile
                .plan(effect)
                .ok_or("effect unavailable in matched profile lab")?,
            frames: Vec::new(),
        })
    }
    pub const fn plan(&self) -> Plan {
        self.plan
    }
    pub fn record(&mut self, s: Sample<'_>) -> R<()> {
        if self.frames.len() >= 4
            || s.dispatches != u64::from(self.plan.bound.dispatches)
            || !exact_controls(self.effect, self.plan, s.wire, s.extra_wire)
            || !geometry_matches(self.effect, &s, self.frames.last().map(|f| &f.input))
            || s.original.len() != s.output.len()
            || s.original.len() != (s.source.extent[0] * s.source.extent[1]) as usize
            || s.original.iter().chain(s.output).any(|p| {
                p[..3].iter().any(|v| !(0. ..=64.).contains(v)) || !(0. ..=1.).contains(&p[3])
            })
        {
            return Err("native profile frame/dispatch/wire contract mismatch".into());
        }
        let mut changed = 0usize;
        for (&a, &b) in s.original.iter().zip(s.output) {
            if a[3].to_bits() != b[3].to_bits() {
                return Err("actual profile alpha changed".into());
            }
            changed += usize::from(a[..3] != b[..3]);
        }
        let mut input = s.source;
        input.rgba("effect-original", s.original)?;
        self.frames.push(FrameRow {
            input,
            original: raw(s.original),
            output: raw(s.output),
            wire: s.wire.to_vec(),
            extra: s.extra_wire.map(<[u8]>::to_vec),
            dispatches: s.dispatches,
            changed,
        });
        Ok(())
    }
}
/// Same Windows WARP device and exact scene source bytes across all four
/// independent profile runs. Native source images, not constructed image data.
pub(crate) struct Matrix {
    effect: Effect,
    rows: Vec<Run>,
    frame_count: usize,
    manifest_sha: String,
    manifest: Vec<u8>,
    programs: Vec<Value>,
    adapter: Value,
}
impl Matrix {
    pub fn new(
        g: &Gpu,
        effect: Effect,
        frame_count: usize,
        manifest: &[u8],
        actual_programs: &[&[u8]],
    ) -> R<Self> {
        if !(1..=4).contains(&frame_count) || manifest.is_empty() || manifest.len() > 128 * 1024 {
            return Err("invalid profile matrix frame count/manifest".into());
        }
        let layout = match effect {
            Effect::Ao => gge_shader_pack::Layout::AoOwnedLab,
            Effect::Ssr => gge_shader_pack::Layout::SsrOwnedLab,
            Effect::Diffuse => gge_shader_pack::Layout::DiffuseOwnedLab,
            Effect::Contact => gge_shader_pack::Layout::ContactOwnedLab,
            Effect::Fog => gge_shader_pack::Layout::FogOwnedLab,
            Effect::Water => gge_shader_pack::Layout::WaterOwnedLab,
            Effect::Material => gge_shader_pack::Layout::MaterialOwnedLab,
            Effect::Weather => gge_shader_pack::Layout::WeatherLightLab,
            Effect::CloudShadow => gge_shader_pack::Layout::CloudShadowLab,
            Effect::HdrPost | Effect::CloudVolume => {
                return Err("unsupported owned profile capture".into());
            }
        };
        let programs = codec::program_rows(layout, manifest, actual_programs)?;
        let dx: IDXGIDevice = g.device.cast()?;
        let a: IDXGIAdapter1 = unsafe { dx.GetAdapter()? }.cast()?;
        let d = unsafe { a.GetDesc1()? };
        if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
            || id(&unsafe { g.ctx.GetDevice()? })? != id(&g.device)?
        {
            return Err("profile fixture not actual WARP".into());
        }
        let name = String::from_utf16_lossy(d.Description.split(|&v| v == 0).next().unwrap_or(&[]));
        if name != g.adapter {
            return Err("profile actual native adapter changed".into());
        }
        Ok(Self {
            effect,
            rows: Vec::new(),
            frame_count,
            manifest_sha: sha256_hex(manifest),
            manifest: manifest.to_vec(),
            programs,
            adapter: json!({"backend":"warp","software":true,"name":name,"vendor":d.VendorId,"device":d.DeviceId,"subsys":d.SubSysId,"revision":d.Revision,"flags":d.Flags,"feature_level":g.level}),
        })
    }
    pub fn add(&mut self, run: Run) -> R<()> {
        if self.rows.len() >= 4
            || run.effect != self.effect
            || run.profile != Profile::ALL[self.rows.len()]
            || run.frames.len() != self.frame_count
            || run.frames.last().is_none_or(|f| f.changed == 0)
        {
            return Err("incomplete or nonpositive real profile run".into());
        }
        if let Some(first) = self.rows.first()
            && first.frames.iter().zip(&run.frames).any(|(a, b)| {
                a.input != b.input
                    || a.original != b.original
                    || nonprofile_wires(self.effect, &a.wire, a.extra.as_deref())
                        != nonprofile_wires(self.effect, &b.wire, b.extra.as_deref())
            })
        {
            return Err("native profile source/scene mismatch".into());
        }
        // No artificial weather gain, unsupported material quality knob or
        // claim that changing sample count alters every output pixel.
        for previous in &self.rows {
            if previous.plan == run.plan
                && previous
                    .frames
                    .iter()
                    .zip(&run.frames)
                    .any(|(a, b)| a.wire != b.wire || a.extra != b.extra || a.output != b.output)
            {
                return Err("same matched actual profile controls unstable".into());
            }
        }
        self.rows.push(run);
        Ok(())
    }
    /// Negative receipt test using copies of an actual verified native run.
    /// No altered evidence can enter a report, no new fake render is emitted.
    pub fn verify_refusals(&mut self, run: &Run) -> R<()> {
        let n = self.rows.len();
        if self.effect != Effect::Ao || n != 1 || run.profile != Profile::Performance {
            return Err("wrong actual matrix refusal fixture position".into());
        }
        let mut bad = run.clone();
        bad.frames[0].input.bytes[0] ^= 1;
        if self.add(bad).is_ok() || self.rows.len() != n {
            return Err("mismatched actual source accepted".into());
        }
        let mut bad = run.clone();
        bad.frames[0].wire[16] ^= 1; // nonprofile metric radius wire field
        if self.add(bad).is_ok() || self.rows.len() != n {
            return Err("mismatched nonprofile metric input accepted".into());
        }
        let mut bad = run.clone();
        bad.profile = Profile::Natural;
        if self.add(bad).is_ok() || self.rows.len() != n {
            return Err("duplicate profile accepted".into());
        }
        Ok(())
    }
    pub fn finish(self, g: &Gpu) -> R<()> {
        g.device_ok()?;
        if self.rows.len() != 4 {
            return Err("native profile matrix incomplete".into());
        }
        // Natural is an explicitly softer appearance experiment, distinct from
        // the three equal-strength quality tiers. Weather has no such knob.
        if self.effect != Effect::Weather
            && self.rows[0].frames.last().unwrap().output
                == self.rows[2].frames.last().unwrap().output
        {
            return Err("Natural appearance control had no actual positive witness".into());
        }
        let mut receipts = Vec::new();
        for r in &self.rows {
            let b = r.plan.bound;
            let rows=r.frames.iter().map(|f|json!({"generation":f.input.stamp[0],"frame":f.input.stamp[1],"submission":f.input.stamp[2],"clock_ns":f.input.clock,"camera_cut":f.input.cut,"extent":f.input.extent,"origin_bits":f.input.origin,"projection_bits":f.input.projection,"input_sha256":sha256_hex(&f.input.bytes),"original_sha256":sha256_hex(&f.original),"output_sha256":sha256_hex(&f.output),"wire_sha256":sha256_hex(&f.wire),"wire_le_hex":hex(&f.wire),"extra_wire_sha256":f.extra.as_ref().map(|v|sha256_hex(v)),"extra_wire_le_hex":f.extra.as_ref().map(|v|hex(v)),"actual_dispatches":f.dispatches,"changed_rgb_pixels":f.changed})).collect::<Vec<_>>();
            let receipt = json!({"scope":"owned_native_warp_profile_lab_not_product","effect":self.effect.name(),"mode":r.profile.name(),"tier":r.plan.tier.name(),"primary_control":r.plan.primary,"secondary_control":r.plan.secondary,"structural_bounds":{"dispatches":b.dispatches,"kernel_taps":b.kernel_taps,"visibility_probes_per_tap":b.visibility_probes_per_tap,"rays":b.rays,"march_steps_per_ray":b.march_steps_per_ray,"refinement_per_ray":b.refinements_per_ray,"medium_intervals":b.medium_intervals,"temporal_clamp_neighbors":b.temporal_clamp_neighbors},"adapter":self.adapter,"fxc_manifest_sha256":self.manifest_sha,"exact_matched_source":true,"actual_frames":rows,"gpu_timing":null,"fps":null,"physical_gpu":false,"game":false,"production_preset":false});
            receipts.push(receipt);
        }
        capture::write(&self, g, &receipts)?;
        let mut out = std::io::stdout().lock();
        for receipt in receipts {
            writeln!(
                out,
                "GGE_OWNED_PROFILE {}",
                serde_json::to_string(&receipt)?
            )?;
        }
        out.flush()?;
        Ok(())
    }
}
