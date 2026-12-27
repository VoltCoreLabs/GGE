// Original GGE, MIT. Full actual-ray composition; fresh original weather
// midpoint fallback for every incomplete, incompatible, opaque or sparse tap.
#include "cloud_reduced_common.hlsli"
Texture2D<float4> Background : register(t0);
Texture2D<float4> RayDepth : register(t1);
Texture2D<float4> CoarseTau : register(t2);
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> ReducedDiagnostic : register(u1); // tau,T,0=no hit/1=reduced/2=fallback, actual fallback steps
bool reconstructTau(uint2 pixel,float4 ray,float entry,float exit,out float tau)
{
    tau=0.f;
    if(!currentSky(ray,float2(pixel)+.5f))return false;
    uint2 halfSize=(ExtentStepsSeed.xy+1u)/2u;
    precise float2 grid=(float2(pixel)+.5f)*.5f-.5f;
    int2 base=int2(floor(grid));
    float2 blend=frac(grid);
    // No clamp, single-tap rescue, incomplete or out-of-range neighborhood.
    if(any(base<0)||any(base+1>=int2(halfSize)))return false;
    float4 taps=0.f;
    [unroll] for(uint dy=0u;dy<2u;++dy){[unroll] for(uint dx=0u;dx<2u;++dx)
    {
        uint2 p=uint2(base)+uint2(dx,dy);
        if(any(p*2u+1u>=ExtentStepsSeed.xy))return false;
        float4 q=CoarseTau.Load(int3(p,0));
        if(!all(isfinite(q))||q.x<MinNormal||q.x>MaxDistance||q.y<0.f||q.z<=q.y||q.z>MaxDistance||
           q.w!=float(ExtentStepsSeed.z))return false;
        float3 d=cameraRay(float2(p*2u)+1.f);float e,x;
        if(!unitVector(d)||!clipRay(d,MaxDistance,e,x)||q.y!=e||q.z!=x||
            !segmentNear(ray.xyz,entry,exit,d,e,x))return false;
        taps[dy*2u+dx]=q.x;
    }}
    float mn=min(min(taps.x,taps.y),min(taps.z,taps.w));
    float mx=max(max(taps.x,taps.y),max(taps.z,taps.w));
    if(mx-mn>max(.01f,.20f*mn))return false;
    tau=clamp(lerp(lerp(taps.x,taps.y,blend.x),lerp(taps.z,taps.w,blend.x),blend.y),mn,mx);
    return true;
}
[numthreads(8,8,1)]
void CSCloudReducedCompose(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentStepsSeed.xy,halfSize=(size+1u)/2u;
    if(any(id.xy>=size))return;
    uint w,h;Background.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    RayDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CoarseTau.GetDimensions(w,h);if(any(uint2(w,h)!=halfSize))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReducedDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReducedDiagnostic[id.xy]=float4(0.f,1.f,0.f,0.f);
    float4 source=Background.Load(int3(id.xy,0)),ray=RayDepth.Load(int3(id.xy,0));
    // Literal original malformed-source and valid-source no-work semantics.
    if(!all(isfinite(source))||any(source.rgb<0.f)||any(source.rgb>10000.f)||source.a<0.f||source.a>1.f)
    {
        Composite[id.xy]=0.f;return;
    }
    Composite[id.xy]=source;
    if(!activeControls()||!unitVector(ray.xyz)||!isfinite(ray.w)||ray.w<0.f||ray.w>MaxDistance)return;
    float entry,exit;
    if(!clipRay(ray.xyz,ray.w,entry,exit))return;
    float tau;
    bool reduced=reconstructTau(id.xy,ray,entry,exit,tau);
    [branch] if(!reduced)tau=marchTau(ray.xyz,entry,exit);
    float transmittance;
    Composite[id.xy]=composeTau(source,ray.xyz,tau,transmittance);
    ReducedDiagnostic[id.xy]=float4(tau,transmittance,reduced?1.f:2.f,reduced?0.f:float(ExtentStepsSeed.z));
}
