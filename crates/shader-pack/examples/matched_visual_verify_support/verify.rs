//! Strict read-only imported 23-case visual receipt consistency verifier.
//! Reuse the exact original pure encoding contract on actual provided bytes,
//! never reconstruct missing evidence or make native execution claims.
use super::codec::{self, Adapter, Case, Context, Effect, Pair, Quality, Wire};
use gge_shader_pack::ao;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value};
use std::{fmt, num::NonZeroU64};
type R<T> = Result<T, String>;
pub(crate) const RECEIPT_LIMIT: usize = 128 * 1024;
pub(crate) const RAW_LIMIT: usize = codec::MAX_PIXELS * 16;
pub(crate) const BMP_LIMIT: usize = 122 + codec::MAX_PIXELS * 4;
pub(crate) const NAMES: [&str; 6] = [
    "original.rgba32f",
    "effect-on.rgba32f",
    "original.bmp",
    "effect-on.bmp",
    "shader-manifest.json",
    "complete.json",
];

/// Unlike plain Value deserialization, preserve the original object grammar's
/// duplicate-key refusal, recursively. Afterwards exact recomputed shape and
/// values are compared independently of serde_json feature-dependent map order.
struct Strict(Value);
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Strict;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("bounded JSON without duplicate object keys")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Strict, E> {
                Ok(Strict(Value::Bool(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Strict, E> {
                Ok(Strict(Value::Number(Number::from(v))))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Strict, E> {
                Ok(Strict(Value::Number(Number::from(v))))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Strict, E> {
                Ok(Strict(Value::Number(
                    Number::from_f64(v).ok_or_else(|| E::custom("nonfinite JSON value"))?,
                )))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Strict, E> {
                Ok(Strict(Value::String(v.into())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Strict, E> {
                Ok(Strict(Value::String(v)))
            }
            fn visit_none<E: de::Error>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
                let mut out = Vec::new();
                while let Some(Strict(value)) = a.next_element()? {
                    if out.len() >= 1024 {
                        return Err(de::Error::custom("JSON array size bound"));
                    }
                    out.push(value);
                }
                Ok(Strict(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
                let mut out = Map::new();
                while let Some((key, Strict(value))) = a.next_entry::<String, Strict>()? {
                    if key.len() > 128 || out.len() >= 128 || out.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate or oversized JSON object"));
                    }
                }
                Ok(Strict(Value::Object(out)))
            }
        }
        d.deserialize_any(V)
    }
}
pub(crate) fn strict_json(bytes: &[u8]) -> R<Value> {
    if bytes.is_empty() || bytes.len() > RECEIPT_LIMIT {
        return Err("receipt byte bound".into());
    }
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let Strict(v) = Strict::deserialize(&mut d).map_err(|e| format!("receipt JSON: {e}"))?;
    d.end().map_err(|e| format!("receipt trailing data: {e}"))?;
    if !v.is_object() {
        return Err("receipt must be exact object".into());
    }
    Ok(v)
}
fn get<'a>(v: &'a Value, k: &str) -> R<&'a Value> {
    v.get(k)
        .ok_or_else(|| format!("required receipt field: {k}"))
}
fn string<'a>(v: &'a Value, k: &str) -> R<&'a str> {
    get(v, k)?
        .as_str()
        .ok_or_else(|| format!("receipt string: {k}"))
}
fn u64v(v: &Value, k: &str) -> R<u64> {
    get(v, k)?
        .as_u64()
        .ok_or_else(|| format!("receipt integer: {k}"))
}
fn u32v(v: &Value, k: &str) -> R<u32> {
    u32::try_from(u64v(v, k)?).map_err(|_| format!("receipt u32 overflow: {k}"))
}
fn boolean(v: &Value, k: &str) -> R<bool> {
    get(v, k)?
        .as_bool()
        .ok_or_else(|| format!("receipt boolean: {k}"))
}
fn words<const N: usize>(v: &Value, k: &str) -> R<[u32; N]> {
    let a = get(v, k)?
        .as_array()
        .ok_or_else(|| format!("receipt integer array: {k}"))?;
    if a.len() != N {
        return Err(format!("receipt integer array extent: {k}"));
    }
    let mut out = [0; N];
    for (dst, x) in out.iter_mut().zip(a) {
        *dst = u32::try_from(
            x.as_u64()
                .ok_or_else(|| format!("receipt integer array value: {k}"))?,
        )
        .map_err(|_| format!("receipt integer array overflow: {k}"))?;
    }
    Ok(out)
}
pub(crate) fn case(v: &Value) -> R<Case> {
    if u64v(v, "schema")? != 1 || string(v, "scope")? != "owned_native_warp_matched_pair_only" {
        return Err("unsupported capture receipt/schema scope".into());
    }
    let effect = match string(v, "effect")? {
        "g02-ao" => Effect::Ao,
        "g05-ssr" => Effect::Ssr,
        "g03-g04-diffuse" => Effect::Diffuse,
        "g06-contact" => Effect::Contact,
        "g11-weather" => Effect::Weather,
        "g07-fog" => Effect::Fog,
        "g09-water" => Effect::Water,
        "g10-material" => Effect::Material,
        "g08-cloud-shadow" => Effect::CloudShadow,
        _ => return Err("unknown effect case".into()),
    };
    let quality = match string(v, "quality")? {
        "reference" => Quality::Reference,
        "low" => Quality::Low,
        "balanced" => Quality::Balanced,
        "high" => Quality::High,
        _ => return Err("unknown quality case".into()),
    };
    let c = Case { effect, quality };
    if matches!(effect, Effect::Weather | Effect::Material) != (quality == Quality::Reference)
        || string(v, "case")? != c.name()
    {
        return Err("invalid closed effect/quality case".into());
    }
    Ok(c)
}
fn geometry(v: &Value, q: Quality, prior: bool) -> R<ao::Frame> {
    let id = |k| NonZeroU64::new(u64v(v, k)?).ok_or_else(|| format!("zero stamp: {k}"));
    let p = if prior {
        words(v, "projection_bits")?
    } else {
        words(get(v, "projection")?, "bits")?
    };
    let [near, far, x, y] = p.map(f32::from_bits);
    let extent = words(v, "extent")?;
    let origin = words(v, "origin_bits")?.map(f32::from_bits);
    Ok(ao::Frame {
        stamp: ao::Stamp {
            generation: id("generation")?,
            frame: id("frame")?,
            submission: id("submission")?,
        },
        extent,
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin,
        clock_ns: u64v(v, "clock_ns")?,
        camera_cut: boolean(v, "camera_cut")?,
        projection: ao::Projection {
            near,
            far,
            tan_half_fov: [x, y],
        },
        settings: ao::Settings {
            radius_m: 1.5,
            angular_bias: 0.04,
            strength: 1.,
            quality: match q {
                Quality::Reference | Quality::Low => ao::Quality::Low,
                Quality::Balanced => ao::Quality::Balanced,
                Quality::High => ao::Quality::High,
            },
        },
    })
}
fn context(v: &Value) -> R<Context> {
    let case = case(v)?;
    let f = get(v, "frame")?;
    let geometry = geometry(f, case.quality, false)?;
    let prior = get(v, "prior_frame")?;
    let prior = if prior.is_null() {
        None
    } else {
        Some(self::geometry(prior, case.quality, true)?)
    };
    let seed = get(f, "seed")?;
    let seed = if seed.is_null() {
        None
    } else {
        Some(
            u32::try_from(seed.as_u64().ok_or("seed must be uint")?)
                .map_err(|_| "seed overflow")?,
        )
    };
    let a = get(v, "adapter")?;
    Ok(Context {
        case,
        geometry,
        prior,
        seed,
        adapter: Adapter {
            name: string(a, "description")?.to_owned(),
            vendor_id: u32v(a, "vendor_id")?,
            device_id: u32v(a, "device_id")?,
            subsys_id: u32v(a, "subsys_id")?,
            revision: u32v(a, "revision")?,
            flags: u32v(a, "flags")?,
            feature_level: u32v(a, "feature_level")?,
        },
        executable_sha256: string(v, "test_executable_sha256")?.to_owned(),
        utc_unix_seconds: u64v(v, "capture_utc_unix_seconds")?,
        utc_subsec_nanos: u32v(v, "capture_utc_subsec_nanos")?,
    })
}
/// Exact selected case from the existing authored fixture hook. Especially
/// important for stamps/axes/clock fields not all represented in effect CBs.
/// This checks declared fixture identity, not actual GPU execution authority.
fn selected_scene(ctx: &Context) -> R<()> {
    let g = ctx.geometry;
    let (seq, clock, origin, prior, seed) = match ctx.case.effect {
        Effect::Ao => (4, 33_333_333, [0.41, 0.06, 0.], Some((3, 0, [0.; 3])), None),
        Effect::Ssr | Effect::Diffuse | Effect::Contact => (
            4,
            4 * 33_333_333,
            [0.15, 0., 0.],
            Some((3, 3 * 33_333_333, [0.; 3])),
            None,
        ),
        Effect::Fog | Effect::Water | Effect::Weather => (4, 6_000_000_000, [0.; 3], None, None),
        Effect::Material => (2, 20_000_000, [0.; 3], None, None),
        Effect::CloudShadow => (2, 0, [0.; 3], None, Some(0x1234_5678)),
    };
    let valid = |f: ao::Frame, seq: u64, clock: u64, origin: [f32; 3]| {
        f.stamp.generation.get() == 1
            && f.stamp.frame.get() == seq
            && f.stamp.submission.get() == seq
            && f.clock_ns == clock
            && !f.camera_cut
            && f.extent == [32, 24]
            && f.origin.map(f32::to_bits) == origin.map(f32::to_bits)
            && [
                f.projection.near,
                f.projection.far,
                f.projection.tan_half_fov[0],
                f.projection.tan_half_fov[1],
            ]
            .map(f32::to_bits)
                == [0.5f32, 20., 0.72, 0.54].map(f32::to_bits)
    };
    if !valid(g, seq, clock, origin)
        || ctx.seed != seed
        || !match (prior, ctx.prior) {
            (None, None) => true,
            (Some((s, t, o)), Some(p)) => valid(p, s, t, o),
            _ => false,
        }
    {
        return Err(
            "receipt does not identify exact authored selected visual fixture frame/seed".into(),
        );
    }
    Ok(())
}
fn hex(s: &str, n: usize) -> R<Vec<u8>> {
    if n == 0
        || n > 144
        || s.len() != 2 * n
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return Err("bounded exact constant hex wire".into());
    }
    (0..n)
        .map(|i| {
            u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| "invalid hex wire".into())
        })
        .collect()
}
fn raw(bytes: &[u8], extent: [u32; 2]) -> R<Vec<[f32; 4]>> {
    let count = extent[0]
        .checked_mul(extent[1])
        .ok_or("raw extent overflow")? as usize;
    if count == 0
        || count > codec::MAX_PIXELS
        || extent.iter().any(|&v| v > 4096)
        || bytes.len() != count * 16
    {
        return Err("exact raw byte/extent mismatch".into());
    }
    Ok(bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|b| {
            std::array::from_fn(|i| {
                f32::from_bits(u32::from_le_bytes(
                    b[i * 4..(i + 1) * 4].try_into().unwrap(),
                ))
            })
        })
        .collect())
}
pub(crate) struct Evidence<'a> {
    pub receipt: &'a [u8],
    pub manifest: &'a [u8],
    pub trusted_manifest: &'a [u8],
    pub programs: &'a [&'a [u8]],
    pub original: &'a [u8],
    pub after: &'a [u8],
    pub original_bmp: &'a [u8],
    pub after_bmp: &'a [u8],
}
#[derive(Debug)]
pub(crate) struct ResultPair {
    pub case: String,
    pub changed_pixels: usize,
    pub extent: [u32; 2],
    pub declared_test_exe_sha: String,
}
pub(crate) fn verify(e: Evidence<'_>) -> R<ResultPair> {
    let v = strict_json(e.receipt)?;
    let ctx = context(&v)?;
    selected_scene(&ctx)?;
    if e.manifest.is_empty()
        || e.manifest.len() > codec::MAX_MANIFEST
        || e.manifest != e.trusted_manifest
        || e.original_bmp.len() > BMP_LIMIT
        || e.after_bmp.len() > BMP_LIMIT
    {
        return Err("receipt exact trusted manifest or preview byte bound".into());
    }
    let rows = get(&v, "constant_wires")?
        .as_array()
        .ok_or("constant wires must be array")?;
    if !(1..=2).contains(&rows.len()) {
        return Err("constant wire count".into());
    }
    let buffers = rows
        .iter()
        .map(|r| hex(string(r, "little_endian_hex")?, u32v(r, "bytes")? as usize))
        .collect::<R<Vec<_>>>()?;
    let wires = rows
        .iter()
        .zip(&buffers)
        .map(|(r, b)| {
            Ok(Wire {
                program: string(r, "program")?,
                slot: u8::try_from(u64v(r, "slot")?).map_err(|_| "constant slot overflow")?,
                bytes: b,
            })
        })
        .collect::<R<Vec<_>>>()?;
    let before = raw(e.original, ctx.geometry.extent)?;
    let after = raw(e.after, ctx.geometry.extent)?;
    if !before.iter().any(|p| p[..3].iter().any(|&x| x > 0.)) {
        return Err("matched source contains no positive RGB".into());
    }
    // Re-encode the supplied exact native raw bytes and declared constant words
    // using the original closed codec. Its strict wire/projection/prior/quality
    // and numeric alpha/changed validations must pass; no missing data guessed.
    let encoded = codec::encode(
        &ctx,
        Pair {
            manifest: e.trusted_manifest,
            programs: e.programs,
            wires: &wires,
            before: &before,
            after: &after,
        },
    )?;
    let actual_files = [e.original, e.after, e.original_bmp, e.after_bmp, e.manifest];
    if encoded
        .files
        .iter()
        .zip(actual_files)
        .any(|((_, bytes), actual)| bytes.as_slice() != actual)
    {
        return Err("actual supplied raw/BMP bytes differ from exact recomputed preview".into());
    }
    // Independent strict import parser refuses duplicate keys, and comparison
    // of entire recomputed schema rejects missing/unknown/contradictory claims.
    // serde_json map order may differ with preserve_order feature unification;
    // object key order is not authority, values and full shape are.
    if strict_json(&encoded.receipt)? != v {
        return Err("receipt metadata/hash/claim differs from exact recomputed record".into());
    }
    Ok(ResultPair {
        case: ctx.case.name(),
        changed_pixels: encoded.changed_pixels,
        extent: ctx.geometry.extent,
        declared_test_exe_sha: ctx.executable_sha256,
    })
}
