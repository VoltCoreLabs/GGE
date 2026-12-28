// Original GGE, MIT. Distinct owned longitudinal stratified temporal march.
#define GGE_CLOUD_WEATHER_REFERENCE 1
#define GGE_CLOUD_TEMPORAL_MARCH 1
// Original GGE, MIT. P06.1a laboratory reference: finite 3D density, no game input,
// no temporal feedback, no secondary sun shadow ray, no exposure or tone mapping.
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
#ifdef GGE_CLOUD_WEATHER_REFERENCE
    float4 WeatherShape;    // coverage, extinction gain, edge feather, vertical taper
#endif
    uint4 JitterPhase;      // actual submission modulo 8, reserved zero
};
Texture2D<float4> Background : register(t0); // same-frame owned, linear Rec.709 + alpha
Texture2D<float4> RayDepth : register(t1);   // unit world-space ray xyz + first opaque distance in metres
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> ScatterT : register(u1); // RGB premultiplied cloud radiance, A transmittance
#ifdef GGE_CLOUD_TEMPORAL_MARCH
RWTexture2D<float4> CloudGeometry : register(u2); // optical-depth centroid, entry, exit, opaque distance
#endif
// Native test-only instrumentation of the same weather march. Never part of
// a production/temporal/shadow bundle or its resource ABI.
#if defined(GGE_CLOUD_DETAIL_COUNTS)
#if !defined(GGE_CLOUD_WEATHER_REFERENCE) || defined(GGE_CLOUD_TEMPORAL_MARCH)
#error Detail counts require the standalone weather reference fixture
#endif
RWTexture2D<float4> DetailCounts : register(u2); // midpoint count, detail calls, zero mask, zero variation
#endif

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
#if defined(GGE_CLOUD_TEMPORAL_MARCH)
#define GGE_CLOUD_ENTRY CSCloudJitterMarch
#elif defined(GGE_CLOUD_WEATHER_REFERENCE)
#define GGE_CLOUD_ENTRY CSCloudWeatherReference
#else
#define GGE_CLOUD_ENTRY CSCloudReference
#endif
// Dedicated screen-pixel phase hash, independent of the density coordinates.
float stratifiedPhase(uint2 pixel)
{
    uint h = ExtentStepsSeed.w ^ 0x4a697438u ^ (pixel.x * 0x9e3779b9u) ^ (pixel.y * 0x85ebca6bu);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    h *= 0x846ca68bu;
    h ^= h >> 16;
    uint phase = JitterPhase.x;
    uint reverse3 = ((phase & 1u) << 2) | (phase & 2u) | ((phase & 4u) >> 2);
    return (float(reverse3 ^ (h & 7u)) + 0.5f) * 0.125f;
}
[numthreads(8,8,1)]
void GGE_CLOUD_ENTRY(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= ExtentStepsSeed.xy)) return;
    uint w, h;
    Background.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    RayDepth.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    Composite.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    ScatterT.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
#ifdef GGE_CLOUD_DETAIL_COUNTS
    DetailCounts.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    DetailCounts[id.xy] = 0.f;
    uint3 detailCounts = 0u;
#endif

#ifdef GGE_CLOUD_TEMPORAL_MARCH
    CloudGeometry.GetDimensions(w,h);
    if (any(uint2(w,h) != ExtentStepsSeed.xy)) return;
    CloudGeometry[id.xy] = float4(0,0,0,-1);
#endif

    float4 source = Background.Load(int3(id.xy,0));
    float4 ray = RayDepth.Load(int3(id.xy,0));
    // Malformed radiance is an invalid fixture input, not a cloud. Return a finite diagnostic
    // zero; callers must validate their synthetic producer. Invalid settings/ray do no cloud work.
    if (!all(isfinite(source)) || any(source.rgb < 0.0) ||
        any(source.rgb > 10000.0) || source.a < 0.0 || source.a > 1.0)
    {
        Composite[id.xy] = float4(0,0,0,0);
        ScatterT[id.xy] = float4(0,0,0,1);
        return;
    }
    Composite[id.xy] = source;
    ScatterT[id.xy] = float4(0,0,0,1);
    if (JitterPhase.x >= 8u || any(JitterPhase.yzw != 0u)) return;
    if (!validSettings() || !unitVector(ray.xyz) || !isfinite(ray.w) ||
        ray.w < 0.0 || ray.w > MaxDistance || BoxMinExtinction.w == 0.0) return;
#ifdef GGE_CLOUD_WEATHER_REFERENCE
    // Host bypasses globally empty weather before dispatch. Defend against malformed
    // or precision-empty b0 from a caller which did not use the admission contract.
    if (!validWeather() || weatherThreshold() == 1.0f || weatherPeak() < MinNormal) return;
#endif

    float entry, exit;
    if (!clipRay(ray.xyz, ray.w, entry, exit)) return;
    float interval = exit - entry;
    // Constant effective source radiance along the ray lets us integrate extinction first
    // and use its exact complementary weight rather than repeatedly rounding radiance.
    float tau = 0.0;
#ifdef GGE_CLOUD_TEMPORAL_MARCH
    float moment = 0.0;
    CloudGeometry[id.xy] = float4(0,entry,exit,ray.w);
#endif
#ifndef GGE_CLOUD_WEATHER_REFERENCE
    [branch] if (BoxMaxVariation.w == 0.0) tau = interval * BoxMinExtinction.w;
    else
#endif
    {
        const float step = interval / float(ExtentStepsSeed.z);
        // Foreground does not have temporal reuse. Keep its midpoint estimator.
        // On very small represented strata, use the same midpoint rather than
        // claiming a distinct phase which rounded to a boundary.
        float samplePhase = stratifiedPhase(id.xy);
        bool sky = asuint(ray.w) == asuint(MaxDistance);
        [loop] for (uint n = 0u; n < 64u; ++n)
        {
            if (n >= ExtentStepsSeed.z) break;
            float midpoint = entry + (float(n) + 0.5) * step;
            float t = midpoint;
            [branch] if (sky)
            {
                precise float lo = entry + float(n) * step;
                precise float hi = min(entry + float(n + 1u) * step, exit);
                precise float candidate = entry + (float(n) + samplePhase) * step;
                if (candidate > lo && candidate < hi && candidate >= entry && candidate <= exit)
                    t = candidate;
            }
            // Never evaluate the field beyond the actual clipped opaque path.
            if (!(t >= entry && t <= exit))
            {
                CloudGeometry[id.xy] = float4(0,0,0,-1);
                return;
            }
#ifdef GGE_CLOUD_DETAIL_COUNTS
            uint detailPath;
            float optical = weatherExtinction(OriginTime.xyz + t * ray.xyz, detailPath) * step;
            if (detailPath == 1u) detailCounts.y++;
            else if (detailPath == 2u) detailCounts.z++;
            else detailCounts.x++;
#else
            float optical = extinction(OriginTime.xyz + t * ray.xyz) * step;
#endif
            tau += optical;
#ifdef GGE_CLOUD_TEMPORAL_MARCH
            moment += t * optical;
#endif
        }
    }
    #ifdef GGE_CLOUD_TEMPORAL_MARCH
    if (tau > 1e-5f)
        CloudGeometry[id.xy] = float4(clamp(moment / tau, entry, exit), entry, exit, ray.w);
    #endif
#ifdef GGE_CLOUD_DETAIL_COUNTS
    DetailCounts[id.xy] = float4(float(detailCounts.x + detailCounts.y + detailCounts.z), float3(detailCounts));
#endif
    float transmittance = exp(-tau);
    // Stabilize the 1-exp(-tau) near-zero cancellation in f32.
    float opacity = tau < 0.001 ? tau * (1.0 - 0.5 * tau) : 1.0 - transmittance;
    float g = SunDirectionG.w;
    float mu = clamp(dot(ray.xyz, SunDirectionG.xyz), -1.0, 1.0);
    float denominator = 1.0 + g * g - 2.0 * g * mu;
    float phase = (1.0 - g * g) / (12.566370614359172 * denominator * sqrt(denominator));
    float3 scatter = opacity * (Ambient.rgb + phase * SunRadiance.rgb);
    // Preserve source alpha; no claim about host transparency, premultiplication, or HUD.
    Composite[id.xy] = float4(transmittance * source.rgb + scatter, source.a);
    ScatterT[id.xy] = float4(scatter, transmittance);
}
