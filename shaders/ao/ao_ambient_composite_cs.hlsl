// Original GGE, MIT. Only the explicitly qualified *owned diffuse ambient contribution*
// is occluded. Direct/emissive/other lighting and straight alpha remain in original source.
// This pass is not available for a game stage or an HDR buffer with unknown light decomposition.
#include "ao_common.hlsli"
Texture2D<float4> OriginalColor : register(t0);
Texture2D<float4> OwnedAmbient : register(t1); // RGB exact nonnegative ambient contribution, w reserved zero
Texture2D<float4> ResolvedAo : register(t2);
RWTexture2D<float4> Composite : register(u0);
[numthreads(8,8,1)]
void CSAoAmbientComposite(uint3 id:SV_DispatchThreadID)
{
    uint w,h;OriginalColor.GetDimensions(w,h);uint2 size=uint2(w,h);
    if(any(id.xy>=size)||any(size==0u)||any(size>4096u)||size.x*size.y>262144u)return;
    OwnedAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedAo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 original=OriginalColor.Load(int3(id.xy,0));
    float4 ambient=OwnedAmbient.Load(int3(id.xy,0));
    float4 ao=ResolvedAo.Load(int3(id.xy,0));
    if(!all(isfinite(original))||any(original.rgb<0.f)||any(original.rgb>10000.f)||original.a<0.f||original.a>1.f)
    {Composite[id.xy]=float4(0,0,0,0);return;} // invalid diagnostic source, not a valid color
    Composite[id.xy]=original; // exact bypass for sky/invalid AO or unknown decomposition
    if(!all(isfinite(ambient))||any(ambient.rgb<0.f)||any(ambient.rgb>original.rgb)||ambient.w!=0.f||!validAo(ao)||ao.x==1.f)return;
    Composite[id.xy]=float4(max(original.rgb-ambient.rgb*(1.f-ao.x),0.f),original.a);
}
