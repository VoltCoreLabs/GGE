// Original GGE fixture for static world geometry under a moving camera (MIT).
#include "surface_interface.hlsli"

struct SurfaceInput
{
    float3 worldPosition : POSITION0;
    float3 worldNormal   : NORMAL0;
};

SurfaceVertex VSMain(SurfaceInput v)
{
    SurfaceVertex o;
    const float4 world = float4(v.worldPosition, 1.0);
    o.currentClip = mul(world, CurrentVP);
    o.rasterPosition = o.currentClip;
    o.worldNormal = v.worldNormal;
    // In particular, do not interpret an uninitialized previous camera as a valid reprojection.
    o.previousClip = Controls.x == 1.0 ? mul(world, PreviousVP) : float4(0.0, 0.0, 0.0, 0.0);
    return o;
}
