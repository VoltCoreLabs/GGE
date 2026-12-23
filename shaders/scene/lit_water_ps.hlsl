// Original GGE synthetic lighting/material fixture (MIT).
// Reuse exactly the released surface/temporal evaluation, not a second version.
#define GGE_NESTED_SURFACE_EVALUATION
#include "surface_ps.hlsl"
#undef GGE_NESTED_SURFACE_EVALUATION

cbuffer DrawLightMaterial : register(b1)
{
    float4 ToLightIntensity; // directional source, unit tangent-free world direction, scalar strength
    float4 AlbedoWater;      // RGB is diffuse linear reflectance; w is the per-mesh water flag: 0 or 1
    float4 AmbientReserved;  // RGB ambient diffuse illumination, reserved w must be zero
};

struct LitSurface
{
    float4 normalAndValid : SV_Target0;
    float4 motionAndState : SV_Target1;
    float4 sceneRadiance : SV_Target2;
    uint waterMask : SV_Target3;
};

// All resources here belong to the synthetic lab; not a model of real GTA water.
// Invalid constants or normals leave all MRTs and the native depth sample unchanged.
LitSurface lightAndTag(SurfaceOutput surface)
{
    [branch] if (surface.normalAndValid.w != 1.0 ||
                 !all(isfinite(ToLightIntensity)) || !all(isfinite(AlbedoWater)) ||
                 !all(isfinite(AmbientReserved)) || AmbientReserved.w != 0.0 ||
                 abs(dot(ToLightIntensity.xyz, ToLightIntensity.xyz) - 1.0) > 0.001 ||
                 ToLightIntensity.w < 0.0 || any(AmbientReserved.xyz < 0.0) ||
                 any(AlbedoWater.rgb < 0.0) || any(AlbedoWater.rgb > 1.0) ||
                 (AlbedoWater.w != 0.0 && AlbedoWater.w != 1.0))
        discard;

    const float cosTheta = max(0.0, dot(surface.normalAndValid.xyz, ToLightIntensity.xyz));
    const float3 rgb = AlbedoWater.rgb * (AmbientReserved.rgb + cosTheta * ToLightIntensity.w);
    [branch] if (!all(isfinite(rgb))) discard;

    LitSurface o;
    o.normalAndValid = surface.normalAndValid;
    o.motionAndState = surface.motionAndState;
    o.sceneRadiance = float4(rgb, 1.0); // scene-linear, deliberately not saturated, sRGB-encoded or tone-mapped
    o.waterMask = AlbedoWater.w == 1.0 ? 1u : 0u;
    return o;
}

LitSurface PSLitNoHistory(SurfaceVertex i)
{
    return lightAndTag(PSNoHistory(i));
}

LitSurface PSLitHistory(SurfaceVertex i)
{
    return lightAndTag(PSHistory(i));
}
