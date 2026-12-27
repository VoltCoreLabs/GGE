// Original GGE, MIT. Owned volumetric single-scattering self-shadow proxy.
// No history, scene/ground occlusion, inferred game input, or timing claim.
#define GGE_CLOUD_WEATHER_REFERENCE 1
cbuffer CloudReference : register(b0)
{
    float4 OriginTime;       // xyz world-space camera (metres), w scripted seconds
    float4 BoxMinExtinction; // xyz world-space lower bound, w max extinction (m^-1)
    float4 BoxMaxVariation;  // xyz upper bound, w homogeneous-to-patterned mix
    float4 WindScale;        // xz world-space m/s, y reserved zero, w noise cells per metre
    float4 SunDirectionG;    // xyz unit to-sun, w Henyey-Greenstein anisotropy
    float4 SunRadiance;      // linear RGB incident radiance, reserved w=0
    float4 Ambient;          // linear RGB isotropic effective source radiance, reserved w=0
    uint4 ExtentStepsSeed;   // xy non-MSAA texel dimensions, z [1,64], w lattice seed
    float4 WeatherShape;    // coverage, extinction gain, edge feather, vertical taper
    uint4 LightSteps;       // 2 or 4 secondary midpoint samples; reserved zero
};
Texture2D<float4> Background : register(t0); // same-frame owned, linear Rec.709 + alpha
Texture2D<float4> RayDepth : register(t1);   // unit world-space ray xyz + first opaque distance in metres
Texture2D<float4> OldComposite : register(t2); // actual same-current literal old march u0
Texture2D<float4> OldScatterT : register(t3); // actual same-current literal old march u1
Texture2D<float4> OldGeometry : register(t4); // actual same-current literal old march u2
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> ScatterT : register(u1); // RGB premultiplied cloud radiance, A transmittance
RWTexture2D<float4> SelfShadowDiagnostic : register(u2); // actual primary/secondary samples, direct loss, total opacity

static const float MaxDistance = 100000.0;
static const float MinNormal = 1.17549435e-38;

bool unitVector(float3 v)
{
    if (!all(isfinite(v)) || any(abs(v) > 1.0f)) return false;
    // Match the Rust binary32 gate: separate products, left-associated adds and subtraction.
    // Precise prevents FXC from contracting into MAD/dot or reassociating the boundary check.
    precise float error = ((v.x * v.x + v.y * v.y) + v.z * v.z) - 1.0f;
    return abs(error) <= 1e-4f;
}
bool validSettings()
{
    return all(isfinite(OriginTime)) && all(abs(OriginTime.xyz) <= MaxDistance) &&
           OriginTime.w >= 0.0 && OriginTime.w <= 10000.0 &&
           all(isfinite(BoxMinExtinction)) && all(isfinite(BoxMaxVariation)) &&
           all(abs(BoxMinExtinction.xyz) <= MaxDistance) && all(abs(BoxMaxVariation.xyz) <= MaxDistance) &&
           all(BoxMaxVariation.xyz - BoxMinExtinction.xyz >= 0.01) &&
           BoxMinExtinction.w >= 0.0 && BoxMinExtinction.w <= 1.0 &&
           BoxMaxVariation.w >= 0.0 && BoxMaxVariation.w <= 1.0 &&
           all(isfinite(WindScale)) && all(abs(WindScale.xz) <= 100.0) &&
           WindScale.y == 0.0 && WindScale.w >= 0.00001 && WindScale.w <= 1.0 &&
           unitVector(SunDirectionG.xyz) && isfinite(SunDirectionG.w) && abs(SunDirectionG.w) <= 0.8 &&
           all(isfinite(SunRadiance)) && all(SunRadiance.xyz >= 0.0) &&
           all(SunRadiance.xyz <= 1000.0) && SunRadiance.w == 0.0 &&
           all(isfinite(Ambient)) && all(Ambient.xyz >= 0.0) && all(Ambient.xyz <= 1000.0) &&
           Ambient.w == 0.0 &&
           all(ExtentStepsSeed.xy >= 1u) && all(ExtentStepsSeed.xy <= 4096u) &&
           ExtentStepsSeed.z >= 1u && ExtentStepsSeed.z <= 64u;
}
#ifdef GGE_CLOUD_WEATHER_REFERENCE
bool validWeather()
{
    return all(isfinite(WeatherShape)) &&
           all(WeatherShape.xy >= 0.0f) && all(WeatherShape.xy <= 1.0f) &&
           WeatherShape.z >= 0.125f && WeatherShape.z <= 0.1875f &&
           WeatherShape.w >= 0.09375f && WeatherShape.w <= 0.25f;
}
// Explicit binary32 admission operations shared with the density field. Do not
// reassociate the threshold or peak product past a mask/shape multiplier.
float weatherThreshold()
{
    precise float threshold = 1.0f - WeatherShape.x;
    return threshold;
}
float weatherPeak()
{
    precise float peak = BoxMinExtinction.w * WeatherShape.y;
    return peak;
}
#endif
bool clipRay(float3 d, float distance, out float entry, out float exit)
{
    entry = 0.0;
    exit = distance;
    [loop] for (uint i = 0u; i < 3u; ++i)
    {
        float o = OriginTime[i];
        float a = BoxMinExtinction[i], b = BoxMaxVariation[i];
        // Avoid division by subnormal or zero. Large finite t (or infinity) from near-parallel
        // normal components can safely be clipped by [0, finite distance].
        [branch] if (abs(d[i]) < MinNormal)
        {
            if (o < a || o > b) return false;
        }
        else
        {
            float x = (a - o) / d[i], y = (b - o) / d[i];
            entry = max(entry, min(x,y));
            exit = min(exit, max(x,y));
        }
        if (exit <= entry) return false;
    }
    return exit > entry;
}

float lattice(int3 cell)
{
    uint3 c = asuint(cell);
    uint h = ExtentStepsSeed.w ^ (c.x * 0x9e3779b9u) ^ (c.y * 0x85ebca6bu) ^ (c.z * 0xc2b2ae35u);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    h *= 0x846ca68bu;
    h ^= h >> 16;
    return float(h >> 8) / 16777215.0;
}
float noise3(float3 q)
{
    int3 cell = int3(floor(q));
    float3 w = frac(q);
    w = w * w * (3.0 - 2.0 * w);
    float x00 = lerp(lattice(cell), lattice(cell + int3(1,0,0)), w.x);
    float x10 = lerp(lattice(cell + int3(0,1,0)), lattice(cell + int3(1,1,0)), w.x);
    float x01 = lerp(lattice(cell + int3(0,0,1)), lattice(cell + int3(1,0,1)), w.x);
    float x11 = lerp(lattice(cell + int3(0,1,1)), lattice(cell + int3(1,1,1)), w.x);
    return lerp(lerp(x00,x10,w.y), lerp(x01,x11,w.y), w.z);
}
#ifdef GGE_CLOUD_WEATHER_REFERENCE
float weatherExtinction(float3 p, out uint detailPath)
#else
float extinction(float3 p)
#endif
{
    float3 q = (p - WindScale.xyz * OriginTime.w) * WindScale.w;
    float height = saturate((p.y - BoxMinExtinction.y) / (BoxMaxVariation.y - BoxMinExtinction.y));
#ifdef GGE_CLOUD_WEATHER_REFERENCE
    // A broad horizontal coverage field and a finer 3D detail field travel in the same
    // advected coordinate system. The fixed lattice plane keeps their roles separate without
    // introducing a weather-dependent seed, offset, or screen-space mask.
    float broad = noise3(float3(q.x * 0.25f, 11.0f, q.z * 0.25f));
    float edge = saturate((broad - weatherThreshold()) / WeatherShape.z);
    float mask = edge * edge * (3.0f - 2.0f * edge);
    float vertical = smoothstep(0.0f, WeatherShape.w, height) *
                     smoothstep(0.0f, WeatherShape.w, 1.0f - height);
    detailPath = 0u; // actual detail field evaluation
    float detail = 1.0f;
#ifndef GGE_CLOUD_UNCONDITIONAL_DETAIL
    // Broad mask is nonnegative (the square also canonicalizes zero). With
    // admitted finite controls/world point, the original finite nonnegative
    // product is exactly +0 when the broad mask is zero. No 3D detail needed.
    if (mask == 0.f) detailPath = 1u;
    // The existing lerp at zero variation is exactly 1. Both skips can use
    // the same identity detail factor without changing the product below.
    else if (BoxMaxVariation.w == 0.f) detailPath = 2u;
    [branch] if (detailPath == 0u)
#endif
    {
        detail = lerp(1.0f, smoothstep(0.2f, 0.8f, noise3(q)), BoxMaxVariation.w);
    }
    // Literal original multiplication order in all modes; no approximate cutoff.
    return weatherPeak() * mask * vertical * detail;
#else
    float vertical = smoothstep(0.0, 0.15, height) * smoothstep(0.0, 0.15, 1.0 - height);
    float field = vertical * smoothstep(0.2, 0.8, noise3(q));
    return BoxMinExtinction.w * lerp(1.0, field, BoxMaxVariation.w);
#endif
}
#ifdef GGE_CLOUD_WEATHER_REFERENCE
float extinction(float3 p)
{
    uint detailPath;
    return weatherExtinction(p, detailPath);
}
#endif
float stableOpacity(float tau)
{
    return tau < 0.001f ? tau * (1.0f - 0.5f * tau) : 1.0f - exp(-tau);
}
// Separate actual forward light ray from each primary midpoint. At most
// sqrt(3)*200000m / minimum admitted unit length < 400000m to the box exit.
// Empty/parallel miss returns zero optical depth, never an invented blocker.
bool clipLight(float3 p, float3 d, out float entry, out float exit)
{
    entry = 0.f;
    exit = 400000.f;
    [loop] for (uint i = 0u; i < 3u; ++i)
    {
        float a = BoxMinExtinction[i], b = BoxMaxVariation[i];
        [branch] if (abs(d[i]) < MinNormal)
        {
            if (p[i] < a || p[i] > b) return false;
        }
        else
        {
            float x = (a - p[i]) / d[i], y = (b - p[i]) / d[i];
            entry = max(entry, min(x,y));
            exit = min(exit, max(x,y));
        }
        if (exit <= entry) return false;
    }
    return exit > entry;
}
float lightTau(float3 worldSample, inout uint samples)
{
    float entry, exit;
    if (!all(isfinite(worldSample)) || !clipLight(worldSample,SunDirectionG.xyz,entry,exit)) return 0.f;
    float step = (exit - entry) / float(LightSteps.x);
    float tau = 0.f;
    [loop] for (uint n = 0u; n < 4u; ++n)
    {
        if (n >= LightSteps.x) break;
        float t = entry + (float(n) + 0.5f) * step;
        tau += extinction(worldSample + t * SunDirectionG.xyz) * step;
        samples++;
    }
    return tau;
}
[numthreads(8,8,1)]
void CSCloudSelfShadow(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= ExtentStepsSeed.xy)) return;
    uint w, h;
    Background.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    RayDepth.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    OldComposite.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    OldScatterT.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    OldGeometry.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    Composite.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    ScatterT.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    SelfShadowDiagnostic.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    SelfShadowDiagnostic[id.xy] = 0.f;
    float4 source = Background.Load(int3(id.xy,0));
    float4 ray = RayDepth.Load(int3(id.xy,0));
    float4 oldColor = OldComposite.Load(int3(id.xy,0));
    float4 oldScatter = OldScatterT.Load(int3(id.xy,0));
    float4 geo = OldGeometry.Load(int3(id.xy,0));
    // The closed graph binds these exact current outputs of the unchanged
    // old compiled native march. Preserve every raw lane unless direct loss
    // is positive; even then inherit actual old transmittance and alpha.
    Composite[id.xy] = oldColor;
    ScatterT[id.xy] = oldScatter;
    if (!all(isfinite(source)) || any(source.rgb < 0.0) ||
        any(source.rgb > 10000.0) || source.a < 0.0 || source.a > 1.0) return;
    if (!validSettings() || !unitVector(ray.xyz) || !isfinite(ray.w) ||
        ray.w < 0.0 || ray.w > MaxDistance || BoxMinExtinction.w == 0.0) return;
    if (!validWeather() || weatherThreshold() == 1.0f || weatherPeak() < MinNormal ||
        (LightSteps.x != 2u && LightSteps.x != 4u) || any(LightSteps.yzw != 0u)) return;
    // The old shader says whether it actually marched, and provides its exact
    // current entry/exit. This is not a history loan or an inferred opacity.
    if (!all(isfinite(geo)) || asuint(geo.w) != asuint(ray.w) ||
        geo.y < 0.f || geo.z <= geo.y || geo.z > ray.w) return;
    float entry = geo.y, exit = geo.z;
    float interval = exit - entry;
    float tau = 0.0;
    float loss = 0.f;
    uint primary = 0u, secondary = 0u;
    bool direct = any(SunRadiance.rgb > 0.f);
    {
        const float step = interval / float(ExtentStepsSeed.z);
        [loop] for (uint n = 0u; n < 64u; ++n)
        {
            if (n >= ExtentStepsSeed.z) break;
            float t = entry + (float(n) + 0.5) * step;
            float optical = extinction(OriginTime.xyz + t * ray.xyz) * step;
            primary++;
            [branch] if (direct && optical > 0.f)
            {
                float prefix = exp(-tau);
                [branch] if (prefix > 0.f)
                {
                    float light = lightTau(OriginTime.xyz + t * ray.xyz,secondary);
                    loss += prefix * stableOpacity(optical) * stableOpacity(light);
                }
            }
            tau += optical;
        }
    }
    // Independent active-loss opacity, not a reconstruction of the old
    // stable-opacity branch from its returned transmittance.
    float opacity = stableOpacity(tau);
    float g = SunDirectionG.w;
    float mu = clamp(dot(ray.xyz, SunDirectionG.xyz), -1.0, 1.0);
    float denominator = 1.0 + g * g - 2.0 * g * mu;
    float phase = (1.0 - g * g) / (12.566370614359172 * denominator * sqrt(denominator));
    loss = clamp(loss,0.f,opacity);
    [branch] if (loss > 0.f)
    {
        // Separate ambient and attenuated direct so very bright incident
        // sunlight cannot cancel a tiny positive ambient term. Component
        // caps reference the actual first native pass, not a recomputed old
        // result that can differ by an ulp under independent FXC optimization.
        precise float3 ambientPart = opacity * Ambient.rgb;
        precise float remaining = opacity - loss;
        precise float3 attenuated = remaining * (phase * SunRadiance.rgb);
        precise float3 separated = ambientPart + attenuated;
        float3 scatter = min(oldScatter.rgb,separated);
        float3 composited = min(oldColor.rgb,oldScatter.a * source.rgb + scatter);
        Composite[id.xy] = float4(composited,oldColor.a);
        ScatterT[id.xy] = float4(scatter,oldScatter.a);
    }
    SelfShadowDiagnostic[id.xy] = float4(float(primary),float(secondary),loss,opacity);
}
