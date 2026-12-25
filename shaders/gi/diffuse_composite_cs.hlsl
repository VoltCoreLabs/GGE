// Original GGE, MIT. Separate owned diffuse additions, no feedback, original alpha.
#include "diffuse_common.hlsli"
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> ResolvedBounce : register(t1);
Texture2D<float4> ResolvedSky : register(t2);
RWTexture2D<float4> Composite : register(u0);
[numthreads(8,8,1)]
void CSDiffuseComposite(uint3 id:SV_DispatchThreadID)
{
    uint w,h;Composite.GetDimensions(w,h);uint2 size=uint2(w,h);
    if(!extentValid(size)||any(id.xy>=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 c=LinearBase.Load(int3(id.xy,0)),b=ResolvedBounce.Load(int3(id.xy,0)),s=ResolvedSky.Load(int3(id.xy,0));
    if(!baseValid(c)){Composite[id.xy]=0.f;return;}
    // Keep actual original bits for every inactive channel; SM5 add-by-zero
    // can erase signed zero or flush a positive subnormal source.
    uint4 raw=asuint(c);
    bool bv=layerValid(b),sv=layerValid(s);
    [unroll] for(uint k=0u;k<3u;++k)
    {
        if(bv&&b[k]>=MinPositiveNormal)raw[k]=asuint(min(asfloat(raw[k])+b[k],64.f));
        if(sv&&s[k]>=MinPositiveNormal)raw[k]=asuint(min(asfloat(raw[k])+s[k],64.f));
    }
    Composite[id.xy]=asfloat(raw);
}
