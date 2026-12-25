// Original GGE, MIT. Native SM5 owned-lab temporal resolve; inputs are explicit metric rays,
// never game depth. History contains only cloud radiance/transmittance, not old scene color.
cbuffer CloudTemporalResolve : register(b0)
{
    float4 CurrentOrigin;          // xyz current world camera, w reserved zero
    float4 PreviousOriginTanX;      // xyz prior camera, w tan horizontal half-FOV
    float4 PreviousRightTanY;       // xyz unit right, w tan vertical half-FOV
    float4 PreviousUpWeight;        // xyz unit up, w history weight [0,0.8]
    float4 PreviousForward;         // xyz unit forward, w reserved zero
    float4 BackAdvection;           // xyz current-to-previous world displacement to subtract, w reserved
    uint4 ExtentHistory;            // xy extent, z 0/1 history admission, w reserved zero
};
Texture2D<float4> Background : register(t0);
Texture2D<float4> RayDepth : register(t1);
Texture2D<float4> CurrentScatterT : register(t2);
Texture2D<float4> CurrentGeometry : register(t3);
Texture2D<float4> PreviousScatterT : register(t4); // null on intentional no-history path
Texture2D<float4> PreviousGeometry : register(t5);
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> ResolvedScatterT : register(u1);
RWTexture2D<float4> Diagnostic : register(u2); // weight, previous x/y (-1 if no reuse), reason

static const float SkyDistance = 100000.f;
static const float MinOpacity = 0.0001f;

bool validUnit(float3 v)
{
    precise float error = ((v.x * v.x + v.y * v.y) + v.z * v.z) - 1.f;
    return all(isfinite(v)) && all(abs(v) <= 1.f) && abs(error) <= 1e-4f;
}
bool validColor(float4 c)
{
    return all(isfinite(c)) && all(c.rgb >= 0.f) && all(c.rgb <= 10000.f) && c.a >= 0.f && c.a <= 1.f;
}
bool validGeometry(float4 g)
{
    return all(isfinite(g)) && g.x > 0.f && g.y >= 0.f && g.x >= g.y &&
           g.z >= g.x && g.z > g.y && g.w >= g.z && g.w <= SkyDistance;
}
float dotOrdered(float3 a, float3 b)
{
    precise float v = ((a.x*b.x+a.y*b.y)+a.z*b.z);
    return v;
}
float3 crossOrdered(float3 a, float3 b)
{
    precise float3 v = float3(a.y*b.z-a.z*b.y, a.z*b.x-a.x*b.z, a.x*b.y-a.y*b.x);
    return v;
}
bool historyWire()
{
    return ExtentHistory.z == 1u && ExtentHistory.w == 0u &&
           all(isfinite(CurrentOrigin)) && all(abs(CurrentOrigin.xyz) <= SkyDistance) && CurrentOrigin.w == 0.f &&
           all(isfinite(PreviousOriginTanX)) && all(abs(PreviousOriginTanX.xyz) <= SkyDistance) &&
           PreviousOriginTanX.w >= .05f && PreviousOriginTanX.w <= 2.f &&
           all(isfinite(PreviousRightTanY)) && validUnit(PreviousRightTanY.xyz) &&
           PreviousRightTanY.w >= .05f && PreviousRightTanY.w <= 2.f &&
           all(isfinite(PreviousUpWeight)) && validUnit(PreviousUpWeight.xyz) &&
           PreviousUpWeight.w > 0.f && PreviousUpWeight.w <= .8f &&
           all(isfinite(PreviousForward)) && validUnit(PreviousForward.xyz) && PreviousForward.w == 0.f &&
           abs(dotOrdered(PreviousRightTanY.xyz, PreviousUpWeight.xyz)) <= 1e-4f &&
           abs(dotOrdered(PreviousRightTanY.xyz, PreviousForward.xyz)) <= 1e-4f &&
           abs(dotOrdered(PreviousUpWeight.xyz, PreviousForward.xyz)) <= 1e-4f &&
           dotOrdered(crossOrdered(PreviousRightTanY.xyz, PreviousUpWeight.xyz), PreviousForward.xyz) >= .9999f &&
           all(isfinite(BackAdvection)) && all(abs(BackAdvection.xyz) <= 25.f) &&
           BackAdvection.y == 0.f && BackAdvection.w == 0.f;
}
float4 composite(float4 source, float4 st)
{
    // Exact current source for zero cloud; the current source alpha is never temporally filtered.
    if (st.a == 1.f && all(st.rgb == 0.f)) return source;
    return float4(st.a * source.rgb + st.rgb, source.a);
}
[numthreads(8,8,1)]
void CSCloudTemporalResolve(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= ExtentHistory.xy) || any(ExtentHistory.xy == 0u) || any(ExtentHistory.xy > 4096u)) return;
    uint w, h;
    Background.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    RayDepth.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    CurrentScatterT.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    CurrentGeometry.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    Composite.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    ResolvedScatterT.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    Diagnostic.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;

    float4 source = Background.Load(int3(id.xy,0));
    float4 fresh = CurrentScatterT.Load(int3(id.xy,0));
    if (!validColor(source) || !validColor(fresh))
    {
        Composite[id.xy] = validColor(source) ? source : float4(0,0,0,0);
        ResolvedScatterT[id.xy] = float4(0,0,0,1);
        Diagnostic[id.xy] = float4(0,-1,-1,1);
        return;
    }
    Composite[id.xy] = composite(source, fresh);
    ResolvedScatterT[id.xy] = fresh;
    Diagnostic[id.xy] = float4(0,-1,-1,0); // no prior frame/admission
    [branch] if (!historyWire()) return; // never access a null previous view on first/cut path
    PreviousScatterT.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;
    PreviousGeometry.GetDimensions(w,h); if (any(uint2(w,h) != ExtentHistory.xy)) return;

    float4 ray = RayDepth.Load(int3(id.xy,0));
    float4 geom = CurrentGeometry.Load(int3(id.xy,0));
    // Conservative lab policy: current and prior rays must be qualified sky. Foreground
    // receives the fresh clip/integration only, never history even at a revealed silhouette.
    Diagnostic[id.xy] = float4(0,-1,-1,1);
    if (!validUnit(ray.xyz) || ray.w != SkyDistance || !validGeometry(geom) ||
        geom.w != SkyDistance || fresh.a >= 1.f-MinOpacity) return;

    float3 relative = CurrentOrigin.xyz + ray.xyz * geom.x - BackAdvection.xyz - PreviousOriginTanX.xyz;
    float z = dot(relative, PreviousForward.xyz);
    Diagnostic[id.xy] = float4(0,-1,-1,2);
    if (z <= 0.f) return;
    float2 uv = float2(.5f + .5f * dot(relative, PreviousRightTanY.xyz) / (z * PreviousOriginTanX.w),
                      .5f - .5f * dot(relative, PreviousUpWeight.xyz) / (z * PreviousRightTanY.w));
    if (!all(isfinite(uv)) || any(uv < 0.f) || any(uv >= 1.f)) return;
    // Never bilinearly interpolate a previous foreground edge with sky. Nearest prior texel,
    // then a separate world-space centroid/depth and optical consistency check.
    uint2 priorPixel = uint2(uv * float2(ExtentHistory.xy));
    if (any(priorPixel >= ExtentHistory.xy)) return;
    float4 old = PreviousScatterT.Load(int3(priorPixel,0));
    float4 oldGeom = PreviousGeometry.Load(int3(priorPixel,0));
    Diagnostic[id.xy] = float4(0,-1,-1,3);
    if (!validColor(old) || !validGeometry(oldGeom) || oldGeom.w != SkyDistance || old.a >= 1.f-MinOpacity) return;
    float expected = length(relative);
    precise float opticalDelta = old.a - fresh.a;
    if (abs(expected - oldGeom.x) > max(2.f, .025f * expected) || abs(opticalDelta) > .15f) return;

    // Clamp all four cloud channels to the current sky neighbourhood (including the fresh
    // center); no radiance/opacity from another frame can grow beyond current support.
    float4 lo = fresh, hi = fresh;
    [unroll] for (int dy = -1; dy <= 1; ++dy)
    {
        [unroll] for (int dx = -1; dx <= 1; ++dx)
        {
            int2 q = int2(id.xy) + int2(dx,dy);
            if (any(q < 0) || any(q >= int2(ExtentHistory.xy))) continue;
            float4 ng = CurrentGeometry.Load(int3(q,0));
            float4 nr = RayDepth.Load(int3(q,0));
            float4 ns = CurrentScatterT.Load(int3(q,0));
            if (ng.w != SkyDistance || nr.w != SkyDistance || !validUnit(nr.xyz) || !validColor(ns)) continue;
            lo = min(lo,ns); hi = max(hi,ns);
        }
    }
    float4 boundedOld = clamp(old,lo,hi);
    float4 resolved = all(boundedOld == fresh) ? fresh : lerp(fresh, boundedOld, PreviousUpWeight.w);
    resolved.a = saturate(resolved.a);
    Composite[id.xy] = composite(source,resolved);
    ResolvedScatterT[id.xy] = resolved;
    Diagnostic[id.xy] = float4(PreviousUpWeight.w, float2(priorPixel), 4);
}
