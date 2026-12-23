// Original GGE synthetic two-MRT pass (MIT); not a GTA G-buffer.
#include "surface_interface.hlsli"

Texture2D<float> PreviousDepth : register(t0); // R32_FLOAT view of the previous native depth target

SurfaceOutput baseOutput(float3 normal)
{
    SurfaceOutput o;
    const float len2 = dot(normal, normal);
    if (len2 > 1e-12 && isfinite(len2))
        o.normalAndValid = float4(normal * rsqrt(len2), 1.0);
    else
        o.normalAndValid = 0.0;
    o.motionAndState = float4(0.0, 0.0, 0.0, 1.0);
    return o;
}

// Separate entry/permutation: no t0, no dummy history, no depth access in the compiled program.
SurfaceOutput PSNoHistory(SurfaceVertex i)
{
    return baseOutput(i.worldNormal);
}

float2 toUv(float2 ndc)
{
    return ndc * float2(0.5, -0.5) + 0.5;
}

SurfaceOutput PSHistory(SurfaceVertex i)
{
    SurfaceOutput o = baseOutput(i.worldNormal);
    // FXC's forced first early-return hint produces X4000 when this entry is inlined
    // inside another PS. The bare entry keeps exactly its original instructions.
#ifndef GGE_NESTED_SURFACE_EVALUATION
    [branch]
#endif
    if (Controls.x != 1.0) return o;
    o.motionAndState.w = 2.0; // invalid coordinates/bindings/clip status
    [branch] if (!all(isfinite(i.currentClip)) || !all(isfinite(i.previousClip)) ||
                 i.currentClip.w <= 0.0 || i.previousClip.w <= 0.0) return o;

    const float3 currNdc = i.currentClip.xyz / i.currentClip.w;
    const float3 prevNdc = i.previousClip.xyz / i.previousClip.w;
    const float2 currUv = toUv(currNdc.xy);
    const float2 prevUv = toUv(prevNdc.xy);
    [branch] if (!all(isfinite(currNdc)) || !all(isfinite(prevNdc)) ||
                 any(currUv < 0.0) || any(currUv >= 1.0) || currNdc.z < 0.0 || currNdc.z > 1.0 ||
                 any(prevUv < 0.0) || any(prevUv >= 1.0) || prevNdc.z < 0.0 || prevNdc.z > 1.0) return o;

    uint width, height;
    PreviousDepth.GetDimensions(width, height);
    const uint2 extent = uint2(width, height);
    [branch] if (width == 0 || height == 0 || !all(isfinite(Controls.yzw)) ||
                 any(Controls.yz != float2(extent)) || Controls.w < 0.0 || Controls.w > 1.0) return o;
    const uint2 pixel = uint2(floor(prevUv * float2(extent)));
    [branch] if (any(pixel >= extent)) return o;

    o.motionAndState.w = 3.0; // prior clear/depth disagreement: disoccluded, reject
    const float sampledZ = PreviousDepth.Load(int3(pixel, 0));
    // With LESS and a clear of 1, exactly 1 means no previous surface.
    [branch] if (!isfinite(sampledZ) || sampledZ < 0.0 || sampledZ >= 1.0 ||
                 abs(prevNdc.z - sampledZ) > Controls.w) return o;
    o.motionAndState = float4(prevUv - currUv, 1.0, 4.0);
    return o;
}
