//! Strict offline consistency of the existing matched native matrix format.
//! Missing earlier pixels, native execution, and authenticity are not inferred.
use super::{
    capture_codec, codec,
    matched_verify::strict_json,
    policy::{Effect, Plan, Profile},
};
use gge_shader_pack::{
    Layout, cloud, fog, sha256_hex, water,
    weather_light::{self, Weather},
};
use serde_json::{Value, json};
type R<T> = Result<T, String>;
pub(crate) const RECEIPT_LIMIT: usize = 128 * 1024;
pub(crate) const RAW_LIMIT: usize = codec::MAX_PIXELS * 16;
pub(crate) const BMP_LIMIT: usize = codec::MAX_PIXELS * 4 + 122;
pub(crate) const SOURCE_LIMIT: usize = 4 * 1024 * 1024;
pub(crate) const NAMES: [&str; 13] = [
    "original.rgba32f",
    "original.bmp",
    "natural.rgba32f",
    "natural.bmp",
    "performance.rgba32f",
    "performance.bmp",
    "balanced.rgba32f",
    "balanced.bmp",
    "quality.rgba32f",
    "quality.bmp",
    "source-inputs.bin",
    "shader-manifest.json",
    "complete-profile.json",
];
const EXTENT: [u32; 2] = [32, 24];
const COUNT: usize = 32 * 24;
const SCOPE: &str = "owned_native_warp_profile_matrix_visual_only";
const SOURCE_SEMANTICS: &str = "same verified actual native final-frame upstream source and four immutable current-frame readback snapshots; earlier active frames are hashes/metadata only; not a whole-engine off benchmark";
pub(crate) fn effect(v: &Value) -> R<Effect> {
    let e = Effect::ALL
        .into_iter()
        .find(|e| v["effect"] == e.name())
        .filter(|e| Profile::Natural.plan(*e).is_some())
        .ok_or("unsupported profile effect")?;
    if v["schema"] != 1 || v["scope"] != SCOPE || v["matrix"] != name(e) {
        return Err("unsupported profile capture schema or directory".into());
    }
    Ok(e)
}
pub(crate) fn name(e: Effect) -> String {
    format!("{}-profile-matrix", e.name())
}
pub(crate) fn layout(e: Effect) -> R<Layout> {
    Ok(match e {
        Effect::Ao => Layout::AoOwnedLab,
        Effect::Ssr => Layout::SsrOwnedLab,
        Effect::Diffuse => Layout::DiffuseOwnedLab,
        Effect::Contact => Layout::ContactOwnedLab,
        Effect::Fog => Layout::FogOwnedLab,
        Effect::Water => Layout::WaterOwnedLab,
        Effect::Material => Layout::MaterialOwnedLab,
        Effect::Weather => Layout::WeatherLightLab,
        Effect::CloudShadow => Layout::CloudShadowLab,
        _ => return Err("unsupported profile effect".into()),
    })
}
fn hash(v: &Value) -> R<&str> {
    let s = v.as_str().ok_or("hash must be lowercase SHA256")?;
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err("hash must be lowercase SHA256".into());
    }
    Ok(s)
}
fn uint(v: &Value) -> R<u64> {
    v.as_u64().ok_or("expected unsigned integer".into())
}
fn u32v(v: &Value) -> R<u32> {
    u32::try_from(uint(v)?).map_err(|_| "uint32 overflow".into())
}
fn list(v: &Value, n: usize) -> R<&[Value]> {
    v.as_array()
        .filter(|a| a.len() == n)
        .map(Vec::as_slice)
        .ok_or("exact array count mismatch".into())
}
fn adapter(v: &Value) -> R<Value> {
    let name = v["name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .ok_or("invalid declared adapter name")?;
    let flags = u32v(&v["flags"])?;
    let fl = u32v(&v["feature_level"])?;
    if flags & 2 == 0 || !matches!(fl, 0xb000 | 0xb100) {
        return Err("declared adapter is not software WARP feature level".into());
    }
    let expected = json!({"backend":"warp","software":true,"name":name,"vendor":u32v(&v["vendor"])?,"device":u32v(&v["device"])?,"subsys":u32v(&v["subsys"])?,"revision":u32v(&v["revision"])?,"flags":flags,"feature_level":fl});
    if &expected != v {
        return Err("closed declared adapter metadata mismatch".into());
    }
    Ok(expected)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Scene {
    pub seq: u64,
    pub clock: u64,
    pub origin: [u32; 3],
    pub projection: [u32; 4],
}
pub(crate) fn frames(e: Effect) -> usize {
    if matches!(e, Effect::Material | Effect::CloudShadow) {
        1
    } else {
        3
    }
}
pub(crate) fn scene(e: Effect, i: usize) -> Scene {
    let seq = 2 + i as u64;
    let (clock, origin): (_, [f32; 3]) = match e {
        Effect::Ao => {
            if i == 2 {
                (33_333_333, [0.41, 0.06, 0.])
            } else {
                (0, [0.; 3])
            }
        }
        Effect::Ssr | Effect::Diffuse | Effect::Contact => (
            seq * 33_333_333,
            if i == 2 { [0.15, 0., 0.] } else { [0.; 3] },
        ),
        Effect::Fog | Effect::Water | Effect::Weather => {
            ([0, 1_000_000_000, 6_000_000_000][i], [0.; 3])
        }
        Effect::Material => (20_000_000, [0.; 3]),
        Effect::CloudShadow => (0, [0.; 3]),
        _ => unreachable!("closed effect"),
    };
    Scene {
        seq,
        clock,
        origin: origin.map(f32::to_bits),
        projection: [0.5f32, 20., 0.72, 0.54].map(f32::to_bits),
    }
}
pub(crate) fn roles(e: Effect) -> Vec<(&'static str, usize)> {
    let mut r = vec![
        ("depth", 4),
        ("normal", 16),
        ("motion", 16),
        ("geometry-original", 16),
        ("ambient", 16),
    ];
    r.extend_from_slice(match e {
        Effect::Ao => &[],
        Effect::Ssr => &[("material", 16)],
        Effect::Diffuse => &[("direct", 16), ("albedo", 16), ("sky", 16)],
        Effect::Contact => &[("direct", 16), ("masks", 16)],
        Effect::Fog => &[("front", 16), ("front-depth", 4), ("front-mask", 16)],
        Effect::Water => &[
            ("surface-depth", 4),
            ("surface-normal", 16),
            ("material", 16),
            ("diffuse", 16),
            ("background-depth", 4),
            ("background-normal", 16),
            ("background-color", 16),
        ],
        Effect::Material => &[
            ("surface-depth", 4),
            ("surface-normal", 16),
            ("material", 16),
            ("albedo", 16),
            ("old-direct", 16),
            ("old-ambient", 16),
            ("skin", 16),
        ],
        Effect::Weather => &[
            ("direct", 16),
            ("component-ambient", 16),
            ("sky", 16),
            ("mask", 16),
        ],
        Effect::CloudShadow => &[
            ("surface-depth", 4),
            ("surface-normal", 16),
            ("direct", 16),
            ("mask", 16),
        ],
        _ => unreachable!("closed effect"),
    });
    r.push(("effect-original", 16));
    r
}
fn take<'a>(b: &mut &'a [u8], n: usize) -> R<&'a [u8]> {
    let (head, tail) = b.split_at_checked(n).ok_or("truncated source packet")?;
    *b = tail;
    Ok(head)
}
fn packet_u32(b: &mut &[u8]) -> R<u32> {
    Ok(u32::from_le_bytes(take(b, 4)?.try_into().unwrap()))
}
fn packet_u64(b: &mut &[u8]) -> R<u64> {
    Ok(u64::from_le_bytes(take(b, 8)?.try_into().unwrap()))
}
fn source(e: Effect, mut b: &[u8], original: &[u8]) -> R<()> {
    if b.len() > SOURCE_LIMIT {
        return Err("source packet byte bound".into());
    }
    let s = scene(e, frames(e) - 1);
    for expected in [1, s.seq, s.seq, s.clock, 0] {
        if packet_u64(&mut b)? != expected {
            return Err("source packet stamp/clock mismatch".into());
        }
    }
    for expected in EXTENT.into_iter().chain(s.origin).chain(s.projection) {
        if packet_u32(&mut b)? != expected {
            return Err("source packet extent/camera mismatch".into());
        }
    }
    for (role, width) in roles(e) {
        let n = packet_u32(&mut b)? as usize;
        if n != role.len()
            || take(&mut b, n)? != role.as_bytes()
            || packet_u32(&mut b)? != width as u32
            || packet_u32(&mut b)? != COUNT as u32
        {
            return Err("source role/width/order/count mismatch".into());
        }
        let bytes = take(&mut b, COUNT * width)?;
        if bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|w| !f32::from_le_bytes(*w).is_finite())
        {
            return Err("nonfinite source packet lane".into());
        }
        if (role == "effect-original"
            || role == "geometry-original"
                && matches!(
                    e,
                    Effect::Ao | Effect::Ssr | Effect::Diffuse | Effect::Contact | Effect::Weather
                ))
            && bytes != original
        {
            return Err("actual packet original alias differs from saved original".into());
        }
    }
    if !b.is_empty() {
        return Err("trailing or extra source role".into());
    }
    Ok(())
}
pub(crate) fn wire_shape(e: Effect) -> (usize, usize, usize) {
    match e {
        Effect::Ao | Effect::Ssr | Effect::Diffuse => (48, 64, 8),
        Effect::Contact => (64, 64, 12),
        Effect::Weather => (64, 0, 12),
        Effect::Fog => (128, 0, 28),
        Effect::Water => (96, 0, 20),
        Effect::Material => (80, 0, 16),
        Effect::CloudShadow => (144, 32, 28),
        _ => unreachable!("closed effect"),
    }
}
fn hex(v: &Value, n: usize) -> R<Vec<u8>> {
    if n == 0 {
        return if v.is_null() {
            Ok(vec![])
        } else {
            Err("unexpected extra constant wire".into())
        };
    }
    let s = v.as_str().ok_or("wire must be lowercase hex")?;
    if s.len() != 2 * n
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return Err("exact wire byte length".into());
    }
    (0..n)
        .map(|i| {
            u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| "invalid hex wire".into())
        })
        .collect()
}
fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}
fn bytes(words: impl IntoIterator<Item = u32>) -> Vec<u8> {
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}
/// All nine supported matrix paths are fixed authored scene/control scripts,
/// not arbitrary imported effects. Compare *every* word to the expected
/// deterministic fixture settings. This rejects malformed equal-across-mode
/// controls even when the caller recomputes every digest. This is parameter
/// arithmetic only, not a reconstruction of missing native frame pixels.
pub(crate) fn expected_wires(e: Effect, p: Plan, i: usize) -> R<(Vec<u8>, Vec<u8>)> {
    let s = scene(e, i);
    let b = p.bound;
    let primary = p.primary.unwrap_or(0.);
    let secondary = p.secondary.unwrap_or(0.);
    let kernel = match b.kernel_taps {
        8 => [4, 2],
        16 => [8, 2],
        32 => [8, 4],
        _ => [0, 0],
    };
    let solar = weather_light::solar_profile(12 * 3600 * weather_light::SECOND_NS)
        .map_err(|why| format!("closed solar fixture: {why:?}"))?;
    let midpoint = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * 0.5) as f32;
    let mul = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| a[k] * b[k]) };
    let mut extra = vec![];
    let mut w = s.projection.to_vec();
    match e {
        Effect::Ao => {
            w.extend(bits(&[1.5, 0.04, primary, 0.]));
            w.extend(EXTENT);
            w.extend(kernel);
        }
        Effect::Ssr => {
            w.extend(bits(&[8., 0.25, primary, 0.]));
            w.extend(EXTENT);
            w.extend([b.march_steps_per_ray, 5]);
        }
        Effect::Diffuse => {
            w.extend(bits(&[3.75, 0.16, primary, secondary]));
            w.extend(EXTENT);
            w.extend(kernel);
        }
        Effect::Contact => {
            w.extend(bits(&[0., 0.6, -0.8, primary, 1.75, 0.16, 0., 0.]));
            w.extend(EXTENT);
            w.extend([b.march_steps_per_ray, 4]);
        }
        Effect::Fog => {
            let clear = fog::Medium::profile(Weather::Clear);
            let target = fog::Medium::profile(Weather::Fog);
            let medium = if i == 2 {
                fog::Medium {
                    density: midpoint(clear.density, target.density),
                    height_falloff: midpoint(clear.height_falloff, target.height_falloff),
                    tint: std::array::from_fn(|k| midpoint(clear.tint[k], target.tint[k])),
                }
            } else {
                clear
            };
            w.extend(s.origin);
            w.extend(bits(&[
                80.,
                medium.density * primary,
                medium.height_falloff,
                0.,
                0.35,
                0.,
                0.6,
                -0.8,
                0.,
            ]));
            w.extend(bits(&mul([2., 1.5, 1.], solar.direct)));
            w.push(0);
            w.extend(bits(&mul([0.3, 0.4, 0.8], solar.sky)));
            w.push(0);
            w.extend(bits(&medium.tint));
            w.push(0);
            w.extend(EXTENT);
            w.extend([b.march_steps_per_ray, 0]);
        }
        Effect::Water => {
            let wet = if i == 2 {
                0.5 * water::weather_wetness(Weather::Rain) * secondary
            } else {
                0.
            };
            w.extend(bits(&[
                10., 0.35, primary, wet, 0.18, 0.08, 0.035, 0., 0., 0.8, -0.6, 0.,
            ]));
            w.extend(bits(&mul([2., 1.5, 1.], solar.direct)));
            w.push(0);
            w.extend(EXTENT);
            w.extend([b.march_steps_per_ray, 5]);
        }
        Effect::Material => {
            w.extend(bits(&[
                0., 0.6, -0.8, primary, 2., 1.5, 1., 0., 0.3, 0.4, 0.5, 0.,
            ]));
            w.extend(EXTENT);
            w.extend([0, 0]);
        }
        Effect::Weather => {
            let mut weather = weather_light::Lighting::IDENTITY;
            if i == 2 {
                let rain = Weather::Rain.profile();
                weather = weather_light::Lighting::new(
                    rain.direct.map(|v| midpoint(1., v)),
                    rain.ambient.map(|v| midpoint(1., v)),
                    rain.sky.map(|v| midpoint(1., v)),
                );
            }
            let product = |a: [f32; 3], b: [f32; 3]| {
                std::array::from_fn(|k| (f64::from(a[k]) * f64::from(b[k])) as f32)
            };
            let light = weather_light::Lighting::new(
                product(solar.direct, weather.direct),
                product(solar.ambient, weather.ambient),
                product(solar.sky, weather.sky),
            );
            return light
                .constants(EXTENT)
                .map(|w| (w.to_vec(), vec![]))
                .map_err(|why| format!("closed weather fixture: {why:?}"));
        }
        Effect::CloudShadow => {
            let params = cloud::weather::Parameters {
                cloud: cloud::Settings {
                    origin: s.origin.map(f32::from_bits),
                    time_seconds: (s.clock as f64 / 1e9) as f32,
                    box_min: [-1.6, 2., 3.7],
                    box_max: [1.6, 5., 6.4],
                    extinction_per_meter: 0.65,
                    variation: 0.65,
                    wind: [0.85, 0.28],
                    noise_scale: 0.45,
                    sun_direction: [0., 1., 0.],
                    anisotropy: 0.35,
                    sun_radiance: [2., 1.5, 1.],
                    ambient: [0.3, 0.4, 0.5],
                    steps: b.march_steps_per_ray,
                    seed: 0x1234_5678,
                },
                weather: cloud::weather::Blend::endpoint(cloud::weather::Profile::Storm),
            };
            let mut receiver = s.projection.to_vec();
            receiver.extend([primary.to_bits(), 0, 0, 0]);
            return params
                .constants(EXTENT)
                .map(|w| (w.to_vec(), bytes(receiver)))
                .map_err(|why| format!("closed cloud fixture: {why:?}"));
        }
        _ => return Err("unsupported profile effect".into()),
    }
    if matches!(
        e,
        Effect::Ao | Effect::Ssr | Effect::Diffuse | Effect::Contact
    ) {
        let prior = scene(e, i.saturating_sub(1));
        let weight = if i == 0 {
            0.
        } else {
            match e {
                Effect::Ao => gge_shader_pack::ao::HISTORY_WEIGHT,
                Effect::Ssr => gge_shader_pack::ssr::HISTORY_WEIGHT,
                Effect::Diffuse => gge_shader_pack::diffuse::HISTORY_WEIGHT,
                Effect::Contact => gge_shader_pack::contact::HISTORY_WEIGHT,
                _ => unreachable!(),
            }
        };
        let mut resolve = s.projection.to_vec();
        resolve.extend(s.origin);
        resolve.push(weight.to_bits());
        resolve.extend(prior.origin);
        resolve.push(0);
        resolve.extend(EXTENT);
        resolve.extend([u32::from(i > 0), if e == Effect::Diffuse { 3 } else { 0 }]);
        extra = bytes(resolve);
    }
    Ok((bytes(w), extra))
}
fn nonprofile(e: Effect, b: &[u8], extra: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let offsets: &[usize] = match e {
        Effect::Ao => &[6, 10, 11],
        Effect::Ssr => &[6, 10],
        Effect::Diffuse => &[6, 7, 10, 11],
        Effect::Contact => &[7, 14],
        Effect::Fog => &[8, 30],
        Effect::Water => &[6, 7, 22],
        Effect::Material => &[7],
        Effect::CloudShadow => &[30],
        _ => &[],
    };
    let mut b = b.to_vec();
    let mut extra = extra.to_vec();
    for &w in offsets {
        b[4 * w..4 * w + 4].fill(0);
    }
    if e == Effect::CloudShadow {
        extra[16..20].fill(0);
    }
    (b, extra)
}
fn changed(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<16>()
        .0
        .iter()
        .zip(b.as_chunks::<16>().0)
        .filter(|(a, b)| {
            (0..3).any(|i| {
                f32::from_le_bytes(a[i * 4..(i + 1) * 4].try_into().unwrap())
                    != f32::from_le_bytes(b[i * 4..(i + 1) * 4].try_into().unwrap())
            })
        })
        .count()
}
#[derive(Debug)]
pub(crate) struct ResultMatrix {
    pub name: String,
    pub declared_test_exe_sha: String,
    pub changed_pixels: [usize; 4],
}
pub(crate) struct Evidence<'a> {
    pub receipt: &'a [u8],
    pub manifest: &'a [u8],
    pub trusted_manifest: &'a [u8],
    pub programs: &'a [&'a [u8]],
    /// Exact writer payload order: original/profile raw and BMP pairs,
    /// followed by source-inputs.bin. Manifest is supplied separately.
    pub data: [&'a [u8]; 11],
}
pub(crate) fn verify(e: Evidence<'_>) -> R<ResultMatrix> {
    let v = strict_json(e.receipt)?;
    let effect = effect(&v)?;
    let n = frames(effect);
    let scene_final = scene(effect, n - 1);
    let adapter = adapter(&v["adapter"])?;
    let exe = hash(&v["test_executable_sha256"])?;
    let seconds = uint(&v["capture_utc_unix_seconds"])?;
    let nanos = u32v(&v["capture_utc_subsec_nanos"])?;
    if nanos >= 1_000_000_000 || e.manifest != e.trusted_manifest {
        return Err("timestamp or exact trusted manifest mismatch".into());
    }
    let programs = codec::program_rows(layout(effect)?, e.manifest, e.programs)?;
    let manifest_sha = sha256_hex(e.manifest);
    let original = e.data[0];
    let outputs = [e.data[2], e.data[4], e.data[6], e.data[8]];
    let encoded = capture_codec::encode(original, outputs, EXTENT)?;
    if encoded
        .iter()
        .zip(e.data)
        .any(|((_, b), a)| b.as_slice() != a)
    {
        return Err("raw/preview bytes differ from exact recomputed image encoding".into());
    }
    let source_bytes = e.data[10];
    source(effect, source_bytes, original)?;
    let source_sha = sha256_hex(source_bytes);
    let original_sha = sha256_hex(original);
    let changed_pixels = outputs.map(|a| changed(original, a));
    if effect != Effect::Weather && outputs[0] == outputs[2] {
        return Err("Natural appearance positive contrast absent".into());
    }
    let rows = list(&v["profiles"], 4)?;
    let mut expected_rows = Vec::new();
    #[derive(PartialEq, Eq)]
    struct Frame {
        source: String,
        original: String,
        output: String,
        wire: Vec<u8>,
        extra: Vec<u8>,
        changed: usize,
    }
    let mut accepted: Vec<(Plan, Vec<Frame>)> = Vec::new();
    for (index, (row, profile)) in rows.iter().zip(Profile::ALL).enumerate() {
        let p = profile.plan(effect).ok_or("unsupported profile plan")?;
        let mut receipt_frames = Vec::new();
        let mut current = Vec::new();
        for (i, f) in list(&row["actual_frames"], n)?.iter().enumerate() {
            let s = scene(effect, i);
            let final_frame = i + 1 == n;
            let (len, extra_len, _) = wire_shape(effect);
            let b = hex(&f["wire_le_hex"], len)?;
            let extra = hex(&f["extra_wire_le_hex"], extra_len)?;
            let expected = expected_wires(effect, p, i)?;
            if b != expected.0 || extra != expected.1 {
                return Err("actual wire/quality/geometry/temporal contract mismatch".into());
            }
            let input = hash(&f["input_sha256"])?.to_owned();
            let orig = hash(&f["original_sha256"])?.to_owned();
            let out = hash(&f["output_sha256"])?.to_owned();
            let count = usize::try_from(uint(&f["changed_rgb_pixels"])?)
                .map_err(|_| "changed count overflow")?;
            if count > COUNT
                || final_frame
                    && (input != source_sha
                        || orig != original_sha
                        || out != sha256_hex(outputs[index])
                        || count != changed_pixels[index]
                        || count == 0)
            {
                return Err("frame hash/changed pixel evidence mismatch".into());
            }
            if count > 0 && orig == out {
                return Err("contradictory actual frame hashes".into());
            }
            let wire_sha = sha256_hex(&b);
            let extra_sha = (!extra.is_empty()).then(|| sha256_hex(&extra));
            receipt_frames.push(json!({"generation":1,"frame":s.seq,"submission":s.seq,"clock_ns":s.clock,"camera_cut":false,"extent":EXTENT,"origin_bits":s.origin,"projection_bits":s.projection,"input_sha256":input,"original_sha256":orig,"output_sha256":out,"wire_sha256":wire_sha,"wire_le_hex":f["wire_le_hex"],"extra_wire_sha256":extra_sha,"extra_wire_le_hex":f["extra_wire_le_hex"],"actual_dispatches":p.bound.dispatches,"changed_rgb_pixels":count}));
            let frame = Frame {
                source: input,
                original: orig,
                output: out,
                wire: b,
                extra,
                changed: count,
            };
            for (prior_plan, prior) in &accepted {
                let a = &prior[i];
                if a.source != frame.source
                    || a.original != frame.original
                    || nonprofile(effect, &a.wire, &a.extra)
                        != nonprofile(effect, &frame.wire, &frame.extra)
                    || *prior_plan == p && a != &frame
                {
                    return Err(
                        "matched source/nonprofile wire or same-control output differs".into(),
                    );
                }
            }
            current.push(frame);
        }
        let b = p.bound;
        expected_rows.push(json!({"scope":"owned_native_warp_profile_lab_not_product","effect":effect.name(),"mode":profile.name(),"tier":p.tier.name(),"primary_control":p.primary,"secondary_control":p.secondary,"structural_bounds":{"dispatches":b.dispatches,"kernel_taps":b.kernel_taps,"visibility_probes_per_tap":b.visibility_probes_per_tap,"rays":b.rays,"march_steps_per_ray":b.march_steps_per_ray,"refinement_per_ray":b.refinements_per_ray,"medium_intervals":b.medium_intervals,"temporal_clamp_neighbors":b.temporal_clamp_neighbors},"adapter":adapter,"fxc_manifest_sha256":manifest_sha,"exact_matched_source":true,"actual_frames":receipt_frames,"gpu_timing":null,"fps":null,"physical_gpu":false,"game":false,"production_preset":false}));
        accepted.push((p, current));
    }
    if effect == Effect::Weather && outputs.iter().any(|x| *x != outputs[0])
        || effect == Effect::Material && (outputs[1] != outputs[2] || outputs[1] != outputs[3])
    {
        return Err("fixed actual profile controls have different final bytes".into());
    }
    let file_rows = NAMES[..12]
        .iter()
        .zip(e.data.into_iter().chain([e.manifest]))
        .map(|(name, data)| json!({"file":name,"bytes":data.len(),"sha256":sha256_hex(data)}))
        .collect::<Vec<_>>();
    let matrix = name(effect);
    let expected = json!({
        "schema":1,"scope":SCOPE,"matrix":matrix,"effect":effect.name(),"capture_utc_unix_seconds":seconds,"capture_utc_subsec_nanos":nanos,
        "source_semantics":SOURCE_SEMANTICS,"extent":EXTENT,"generation":1,"frame":scene_final.seq,"submission":scene_final.seq,"clock_ns":scene_final.clock,"camera_cut":false,
        "origin_bits":scene_final.origin,"projection_bits":scene_final.projection,"actual_source_inputs_sha256":source_sha,"actual_original_sha256":original_sha,"active_frames_per_mode":n,
        "raw_format":"top_left_RGBA32F_little_endian_exact_bits","preview_format":"top_down_BGRA8_BMP_V4_Reinhard_IEC_sRGB_once_straight_alpha",
        "adapter":adapter,"test_executable_sha256":exe,"shader_manifest_sha256":manifest_sha,"programs":programs,
        "profiles":expected_rows,"files":file_rows,"alpha_raw_equal":true,"physical_gpu":false,"game":false,"gpu_timing":null,"fps":null,"production_preset":false,"whole_test_or_release_acceptance":false,
    });
    if v != expected {
        return Err("receipt differs from closed exact recomputed matrix record".into());
    }
    Ok(ResultMatrix {
        name: matrix,
        declared_test_exe_sha: exe.to_owned(),
        changed_pixels,
    })
}
