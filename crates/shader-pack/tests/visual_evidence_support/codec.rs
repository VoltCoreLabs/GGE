//! Test-only bounded matched visual evidence codec. Native callers independently
//! verify actual WARP textures, source/receipt lifetime, bundle and adapter.
//! Portable tests exercise only format math; no native capture is invented.
use gge_shader_pack::{Layout, ao, sha256_hex};
use serde_json::{Value, json};
use std::collections::BTreeSet;
pub(crate) const MAX_PIXELS: usize = 262144;
pub(crate) const MAX_MANIFEST: usize = 128 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Effect {
    Ao,
    Ssr,
    Diffuse,
    Contact,
    Weather,
    Fog,
    Water,
    Material,
    CloudShadow,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Quality {
    Reference,
    Low,
    Balanced,
    High,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Case {
    pub effect: Effect,
    pub quality: Quality,
}
impl Effect {
    pub const fn layout(self) -> Layout {
        match self {
            Self::Ao => Layout::AoOwnedLab,
            Self::Ssr => Layout::SsrOwnedLab,
            Self::Diffuse => Layout::DiffuseOwnedLab,
            Self::Contact => Layout::ContactOwnedLab,
            Self::Weather => Layout::WeatherLightLab,
            Self::Fog => Layout::FogOwnedLab,
            Self::Water => Layout::WaterOwnedLab,
            Self::Material => Layout::MaterialOwnedLab,
            Self::CloudShadow => Layout::CloudShadowLab,
        }
    }
    const fn name(self) -> &'static str {
        match self {
            Self::Ao => "g02-ao",
            Self::Ssr => "g05-ssr",
            Self::Diffuse => "g03-g04-diffuse",
            Self::Contact => "g06-contact",
            Self::Weather => "g11-weather",
            Self::Fog => "g07-fog",
            Self::Water => "g09-water",
            Self::Material => "g10-material",
            Self::CloudShadow => "g08-cloud-shadow",
        }
    }
    const fn fixture(self) -> &'static str {
        match self {
            Self::Ao => "d3d11_ao_owned",
            Self::Ssr => "d3d11_ssr_owned",
            Self::Diffuse => "d3d11_diffuse_owned",
            Self::Contact => "d3d11_contact_owned",
            Self::Weather => "d3d11_weather_light_owned",
            Self::Fog => "d3d11_fog_owned",
            Self::Water => "d3d11_water_owned",
            Self::Material => "d3d11_material_owned",
            Self::CloudShadow => "d3d11_cloud_shadow_owned",
        }
    }
    const fn wires(self) -> &'static [(&'static str, u8, usize, Option<usize>)] {
        // program id, b-slot, bytes, optional width/height word offset.
        match self {
            Self::Ao => &[
                ("ao_reconstruct_cs", 0, 48, Some(8)),
                ("ao_temporal_cs", 0, 64, Some(12)),
            ],
            Self::Ssr => &[
                ("ssr_trace_cs", 0, 48, Some(8)),
                ("ssr_temporal_cs", 0, 64, Some(12)),
            ],
            Self::Diffuse => &[
                ("diffuse_gather_cs", 0, 48, Some(8)),
                ("diffuse_temporal_cs", 0, 64, Some(12)),
            ],
            Self::Contact => &[
                ("contact_trace_cs", 0, 64, Some(12)),
                ("contact_temporal_cs", 0, 64, Some(12)),
            ],
            Self::Weather => &[("weather_light_cs", 0, 64, Some(12))],
            Self::Fog => &[("fog_volume_cs", 0, 128, Some(28))],
            Self::Water => &[("water_wetness_cs", 0, 96, Some(20))],
            Self::Material => &[("material_lighting_cs", 0, 80, Some(16))],
            Self::CloudShadow => &[
                ("cloud_shadow_cs", 0, 144, Some(28)),
                ("cloud_shadow_cs", 1, 32, None),
            ],
        }
    }
}
impl Quality {
    const fn name(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Low => "low",
            Self::Balanced => "balanced",
            Self::High => "high",
        }
    }
    const fn steps(self) -> Option<u32> {
        match self {
            Self::Reference => None,
            Self::Low => Some(16),
            Self::Balanced => Some(32),
            Self::High => Some(64),
        }
    }
    const fn kernel(self) -> Option<[u32; 2]> {
        match self {
            Self::Reference => None,
            Self::Low => Some([4, 2]),
            Self::Balanced => Some([8, 2]),
            Self::High => Some([8, 4]),
        }
    }
}
impl Case {
    pub fn name(self) -> String {
        format!("{}-{}", self.effect.name(), self.quality.name())
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Adapter {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub flags: u32,
    pub feature_level: u32,
}
pub(crate) struct Context {
    pub case: Case,
    pub geometry: ao::Frame,
    pub prior: Option<ao::Frame>,
    pub seed: Option<u32>,
    pub adapter: Adapter,
    pub executable_sha256: String,
    pub utc_unix_seconds: u64,
    pub utc_subsec_nanos: u32,
}
#[derive(Clone, Copy)]
pub(crate) struct Wire<'a> {
    pub program: &'a str,
    pub slot: u8,
    pub bytes: &'a [u8],
}
pub(crate) struct Pair<'a> {
    pub manifest: &'a [u8],
    pub programs: &'a [&'a [u8]],
    pub wires: &'a [Wire<'a>],
    pub before: &'a [[f32; 4]],
    pub after: &'a [[f32; 4]],
}
pub(crate) struct Encoded {
    pub files: Vec<(&'static str, Vec<u8>)>,
    pub receipt: Vec<u8>,
    pub changed_pixels: usize,
}
fn lower_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
fn word(bytes: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(
        bytes[i * 4..(i + 1) * 4]
            .try_into()
            .expect("validated exact wire length"),
    )
}
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        write!(&mut out, "{b:02x}").expect("memory string");
    }
    out
}
fn programs(ctx: &Context, p: &Pair<'_>) -> Result<Vec<Value>, String> {
    program_rows(ctx.case.effect.layout(), p.manifest, p.programs)
}
pub(crate) fn program_rows(
    layout: Layout,
    manifest_bytes: &[u8],
    program_bytes: &[&[u8]],
) -> Result<Vec<Value>, String> {
    let specs = layout.specs();
    if manifest_bytes.is_empty()
        || manifest_bytes.len() > MAX_MANIFEST
        || program_bytes.len() != specs.len()
    {
        return Err("invalid actual manifest/program count or size".into());
    }
    let manifest: Value =
        serde_json::from_slice(manifest_bytes).map_err(|_| "invalid actual manifest JSON")?;
    if manifest["schema"] != 2
        || manifest["abi"] != layout.abi()
        || manifest["effect"]["scope"] != "owned_synthetic_fixture"
    {
        return Err("manifest is not exact declared owned effect ABI".into());
    }
    let rows = manifest["shaders"]
        .as_array()
        .ok_or("missing shader inventory")?;
    if rows.len() != specs.len() {
        return Err("unexpected shader rows".into());
    }
    let mut result = Vec::new();
    for ((spec, row), blob) in specs.iter().zip(rows).zip(program_bytes) {
        if blob.is_empty() || blob.len() > 16 * 1024 * 1024 {
            return Err("invalid actual program byte bound".into());
        }
        let hash = sha256_hex(blob);
        if row["id"] != spec.id
            || row["file"] != spec.file
            || row["entry"] != spec.entry
            || row["profile"] != spec.profile
            || row["bytes"] != blob.len()
            || row["sha256"] != hash
        {
            return Err("actual program bytes do not match exact declared manifest".into());
        }
        result.push(json!({"id":spec.id,"file":spec.file,"bytes":blob.len(),"sha256":hash}));
    }
    Ok(result)
}
fn projection_bits(p: ao::Projection) -> [u32; 4] {
    [
        p.near.to_bits(),
        p.far.to_bits(),
        p.tan_half_fov[0].to_bits(),
        p.tan_half_fov[1].to_bits(),
    ]
}
fn words_match<const N: usize>(wire: &[u8], offset: usize, bits: [u32; N]) -> bool {
    bits.into_iter()
        .enumerate()
        .all(|(i, v)| word(wire, offset + i) == v)
}
fn wires(ctx: &Context, p: &Pair<'_>) -> Result<Vec<Value>, String> {
    let expected = ctx.case.effect.wires();
    if p.wires.len() != expected.len() {
        return Err("wrong actual constant-buffer record count".into());
    }
    let g = ctx.geometry;
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for ((name, slot, len, extent), w) in expected.iter().copied().zip(p.wires) {
        if w.program != name || w.slot != slot || w.bytes.len() != len || !seen.insert((name, slot))
        {
            return Err("wrong actual constant-buffer ABI/order".into());
        }
        if let Some(i) = extent
            && [word(w.bytes, i), word(w.bytes, i + 1)] != g.extent
        {
            return Err("wire extent differs from actual frame".into());
        }
        result.push(json!({"program":name,"slot":slot,"bytes":len,"sha256":sha256_hex(w.bytes),"little_endian_hex":hex(w.bytes)}));
    }
    let b = p.wires[0].bytes;
    // The effect's actual uploaded words are independent evidence wherever
    // geometry is represented. Camera axes are the fixed owner-authored
    // perspective fixture, not an arbitrary inferred matrix. G11 has no
    // geometry CB, and Water/Material only encode projection, not origin.
    let camera_matches = match ctx.case.effect {
        Effect::Weather => true,
        Effect::CloudShadow => {
            words_match(p.wires[1].bytes, 0, projection_bits(g.projection))
                && words_match(b, 0, g.origin.map(f32::to_bits))
                && word(b, 3) == ((g.clock_ns as f64 / 1e9) as f32).to_bits()
        }
        Effect::Fog => {
            words_match(b, 0, projection_bits(g.projection))
                && words_match(b, 4, g.origin.map(f32::to_bits))
        }
        _ => words_match(b, 0, projection_bits(g.projection)),
    };
    if !camera_matches {
        return Err("current geometry metadata contradicts actual constant-buffer words".into());
    }
    let q = ctx.case.quality;
    let valid = match ctx.case.effect {
        Effect::Ao | Effect::Diffuse => q.kernel() == Some([word(b, 10), word(b, 11)]),
        Effect::Ssr => q.steps() == Some(word(b, 10)) && word(b, 11) == 5,
        Effect::Contact => q.steps() == Some(word(b, 14)) && word(b, 15) == 4,
        Effect::Fog => q.steps() == Some(word(b, 30)) && word(b, 31) == 0,
        Effect::Water => q.steps() == Some(word(b, 22)) && word(b, 23) == 5,
        Effect::CloudShadow => q.steps() == Some(word(b, 30)) && ctx.seed == Some(word(b, 31)),
        Effect::Weather | Effect::Material => q == Quality::Reference,
    };
    if !valid || ctx.case.effect != Effect::CloudShadow && ctx.seed.is_some() {
        return Err("quality/seed differs from exact actual constant wire".into());
    }
    let temporal = matches!(
        ctx.case.effect,
        Effect::Ao | Effect::Ssr | Effect::Diffuse | Effect::Contact
    );
    if temporal {
        let wire = p.wires[1].bytes;
        if word(wire, 14) != u32::from(ctx.prior.is_some()) {
            return Err("actual temporal wire/prior presence differs".into());
        }
        if let Some(prior) = ctx.prior
            && (prior.validate().is_err()
                || prior.stamp.generation != g.stamp.generation
                || prior.stamp.submission.get().checked_add(1) != Some(g.stamp.submission.get())
                || prior.extent != g.extent
                || g.camera_cut
                || prior.stamp.frame > g.stamp.frame
                || g.clock_ns
                    .checked_sub(prior.clock_ns)
                    .is_none_or(|v| v > 250_000_000)
                || prior.stamp.frame == g.stamp.frame && prior.clock_ns != g.clock_ns
                || prior.projection != g.projection)
        {
            return Err("invalid current/prior producer stamp".into());
        }
        let prior = ctx.prior.unwrap_or(g);
        let projection = if ctx.case.effect == Effect::Ao {
            prior.projection
        } else {
            g.projection
        };
        if !words_match(wire, 0, projection_bits(projection))
            || !words_match(wire, 4, g.origin.map(f32::to_bits))
            || !words_match(wire, 8, prior.origin.map(f32::to_bits))
        {
            return Err(
                "current/prior geometry metadata contradicts actual temporal wire words".into(),
            );
        }
    } else if ctx.prior.is_some() {
        return Err("stateless effect cannot claim prior image".into());
    }

    Ok(result)
}
fn pixel_valid(p: [f32; 4]) -> bool {
    p[..3].iter().all(|x| (0. ..=64.).contains(x)) && (0. ..=1.).contains(&p[3])
}
fn display(v: f32) -> u8 {
    let t = v / (1. + v);
    let s = if t <= 0.0031308 {
        12.92 * t
    } else {
        1.055 * t.powf(1. / 2.4) - 0.055
    };
    (s.clamp(0., 1.) * 255.).round() as u8
}
fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend(v.to_le_bytes());
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_le_bytes());
}
/// Raw top-left RGBA32F bit patterns and a bounded top-down BGRA8 BMP V4
/// preview. Reinhard + IEC sRGB once, actual straight alpha rounded to UNORM8.
/// No invented pixels, composited background, game/display acceptance or score.
pub(crate) fn encode_pixels(e: [u32; 2], p: &[[f32; 4]]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let n = e[0].checked_mul(e[1]).ok_or("capture extent overflow")? as usize;
    if n == 0
        || n > MAX_PIXELS
        || e.iter().any(|&v| v > 4096)
        || p.len() != n
        || p.iter().any(|&v| !pixel_valid(v))
    {
        return Err("invalid finite actual capture extent/pixels".into());
    }
    let mut raw = Vec::with_capacity(n * 16);
    let mut bmp = Vec::with_capacity(122 + n * 4);
    // BITMAPFILEHEADER 14 + BITMAPV4HEADER 108, BI_BITFIELDS, no row padding
    // because every pixel is four bytes. Negative height denotes top-down.
    bmp.extend(b"BM");
    put_u32(&mut bmp, (122 + n * 4) as u32);
    put_u16(&mut bmp, 0);
    put_u16(&mut bmp, 0);
    put_u32(&mut bmp, 122);
    put_u32(&mut bmp, 108);
    put_u32(&mut bmp, e[0]);
    put_u32(&mut bmp, (-(e[1] as i32)) as u32);
    put_u16(&mut bmp, 1);
    put_u16(&mut bmp, 32);
    put_u32(&mut bmp, 3);
    put_u32(&mut bmp, (n * 4) as u32);
    for v in [
        0,
        0,
        0,
        0,
        0x00ff0000,
        0x0000ff00,
        0x000000ff,
        0xff000000,
        0x7352_4742,
    ] {
        put_u32(&mut bmp, v);
    }
    // CIE XYZ endpoints (9 words) and gamma (3 words) reserved for sRGB.
    bmp.extend([0u8; 48]);
    if bmp.len() != 122 {
        return Err("internal BMP header invariant".into());
    }
    for &v in p {
        for x in v {
            raw.extend(x.to_bits().to_le_bytes());
        }
        bmp.extend([
            display(v[2]),
            display(v[1]),
            display(v[0]),
            (v[3] * 255.).round() as u8,
        ]);
    }
    Ok((raw, bmp))
}
pub(crate) fn encode(ctx: &Context, p: Pair<'_>) -> Result<Encoded, String> {
    let g = ctx.geometry;
    if g.validate().is_err()
        || !lower_hash(&ctx.executable_sha256)
        || ctx.utc_subsec_nanos >= 1_000_000_000
        || ctx.adapter.name.is_empty()
        || ctx.adapter.name.len() > 512
        || ctx.adapter.name.chars().any(char::is_control)
        || ctx.adapter.flags & 2 == 0
        || !matches!(ctx.adapter.feature_level, 0xb000 | 0xb100)
    {
        return Err("invalid actual declared frame/adapter/executable metadata".into());
    }
    let program_rows = programs(ctx, &p)?;
    let wire_rows = wires(ctx, &p)?;
    let (before, before_bmp) = encode_pixels(g.extent, p.before)?;
    let (after, after_bmp) = encode_pixels(g.extent, p.after)?;
    let mut changed = 0usize;
    let mut max_delta = 0f64;
    let mut sum_delta = 0f64;
    for (a, b) in p.before.iter().zip(p.after) {
        if a[3].to_bits() != b[3].to_bits() {
            return Err("actual source/result raw alpha differs".into());
        }
        changed += usize::from(
            a[..3]
                .iter()
                .zip(&b[..3])
                .any(|(x, y)| x.to_bits() != y.to_bits()),
        );
        for (&x, &y) in a[..3].iter().zip(&b[..3]) {
            let delta = (f64::from(x) - f64::from(y)).abs();
            max_delta = max_delta.max(delta);
            sum_delta += delta;
        }
    }
    if changed == 0 || max_delta == 0. {
        return Err("matched actual positive effect pair has no changed RGB pixel".into());
    }
    let files = vec![
        ("original.rgba32f", before),
        ("effect-on.rgba32f", after),
        ("original.bmp", before_bmp),
        ("effect-on.bmp", after_bmp),
        ("shader-manifest.json", p.manifest.to_vec()),
    ];
    let records = files
        .iter()
        .map(|(name, bytes)| json!({"file":name,"bytes":bytes.len(),"sha256":sha256_hex(bytes)}))
        .collect::<Vec<_>>();
    let prior=ctx.prior.map(|p|json!({"generation":p.stamp.generation.get(),"frame":p.stamp.frame.get(),"submission":p.stamp.submission.get(),"clock_ns":p.clock_ns,"camera_cut":p.camera_cut,"extent":p.extent,"origin_bits":p.origin.map(f32::to_bits),"projection_bits":[p.projection.near.to_bits(),p.projection.far.to_bits(),p.projection.tan_half_fov[0].to_bits(),p.projection.tan_half_fov[1].to_bits()]}));
    let receipt = json!({
        "schema":1,"scope":"owned_native_warp_matched_pair_only","effect":ctx.case.effect.name(),"quality":ctx.case.quality.name(),"case":ctx.case.name(),"fixture":ctx.case.effect.fixture(),"shader_abi":ctx.case.effect.layout().abi(),
        "source_semantics":"same verified current native upstream original and active owned effect texture; not a whole-engine off benchmark",
        "capture_utc_unix_seconds":ctx.utc_unix_seconds,"capture_utc_subsec_nanos":ctx.utc_subsec_nanos,
        "adapter":{"driver":"warp","software_adapter":true,"description":ctx.adapter.name,"vendor_id":ctx.adapter.vendor_id,"device_id":ctx.adapter.device_id,"subsys_id":ctx.adapter.subsys_id,"revision":ctx.adapter.revision,"flags":ctx.adapter.flags,"feature_level":ctx.adapter.feature_level},
        "test_executable_sha256":ctx.executable_sha256,
        "geometry_provenance":{"space":"owned_forward_perspective_fixed_axes","current_projection":if ctx.case.effect==Effect::Weather {"owner_fixture_attested"} else {"exact_effect_wire_bits_checked"},"current_origin":if matches!(ctx.case.effect,Effect::Weather|Effect::Water|Effect::Material) {"owner_fixture_attested"} else {"exact_effect_wire_bits_checked"},"clock":if ctx.case.effect==Effect::CloudShadow {"owner_clock_and_exact_f32_wire_time_checked"} else {"owner_fixture_attested"},"prior_origin":if ctx.prior.is_some() {"exact_temporal_wire_bits_checked"} else {"not_used"},"prior_projection":if ctx.prior.is_some() {"exact_equal_current_projection_and_temporal_wire_checked"} else {"not_used"},"stamps_axes_and_cut":"owner_fixture_attested"},
        "frame":{"generation":g.stamp.generation.get(),"frame":g.stamp.frame.get(),"submission":g.stamp.submission.get(),"clock_ns":g.clock_ns,"camera_cut":g.camera_cut,
            "extent":g.extent,"origin_xyz":g.origin,"origin_bits":g.origin.map(f32::to_bits),"projection":{"near":g.projection.near,"far":g.projection.far,"tan_half_fov":g.projection.tan_half_fov,"bits":[g.projection.near.to_bits(),g.projection.far.to_bits(),g.projection.tan_half_fov[0].to_bits(),g.projection.tan_half_fov[1].to_bits()]},"seed":ctx.seed},"prior_frame":prior,
        "raw_format":"top_left_RGBA32F_little_endian_exact_bits","preview_format":"top_down_BGRA8_BMP_V4_Reinhard_IEC_sRGB_once_straight_alpha",
        "programs":program_rows,"constant_wires":wire_rows,"files":records,
        "changed_rgb_pixels":changed,"max_linear_rgb_abs_delta":max_delta,"mean_linear_rgb_abs_delta":sum_delta/(p.before.len()*3)as f64,
        "alpha_raw_equal":true,"timing":"not_measured","physical_gpu":false,"game":false,"whole_test_or_release_acceptance":false,
    });
    let receipt = serde_json::to_vec_pretty(&receipt).map_err(|_| "cannot encode pair receipt")?;
    if receipt.len() > MAX_MANIFEST || files.iter().any(|(_, b)| b.len() > MAX_PIXELS * 16) {
        return Err("bounded capture file exceeds explicit cap".into());
    }
    Ok(Encoded {
        files,
        receipt,
        changed_pixels: changed,
    })
}
