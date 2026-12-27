// Original GGE, MIT. Quarter-area current optical-depth scratch; no history.
#include "cloud_reduced_common.hlsli"
Texture2D<float4> RayDepth : register(t0);
RWTexture2D<float4> CoarseTau : register(u0); // tau, entry, exit, actual midpoint count
[numthreads(8,8,1)]
void CSCloudReducedMarch(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentStepsSeed.xy,halfSize=(size+1u)/2u;
    if(any(id.xy>=halfSize))return;
    uint w,h;CoarseTau.GetDimensions(w,h);if(any(uint2(w,h)!=halfSize))return;
    CoarseTau[id.xy]=0.f;
    RayDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size)||!activeControls())return;
    uint2 base=id.xy*2u;
    // Incomplete blocks never read past the actual full raster.
    if(any(base+1u>=size))return;
    float3 center=cameraRay(float2(base)+1.f);
    float entry,exit;
    if(!unitVector(center)||!clipRay(center,MaxDistance,entry,exit))return;
    [unroll] for(uint dy=0u;dy<2u;++dy){[unroll] for(uint dx=0u;dx<2u;++dx)
    {
        uint2 q=base+uint2(dx,dy);
        float4 ray=RayDepth.Load(int3(q,0));float e,x;
        if(!currentSky(ray,float2(q)+.5f)||!clipRay(ray.xyz,ray.w,e,x)||
            !segmentNear(center,entry,exit,ray.xyz,e,x))return;
    }}
    float tau=marchTau(center,entry,exit);
    CoarseTau[id.xy]=float4(tau,entry,exit,float(ExtentStepsSeed.z));
}
