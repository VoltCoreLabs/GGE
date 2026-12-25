// Original GGE, MIT. Preserve all lighting except explicitly known direct contribution.
#include "contact_common.hlsli"
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedDirect : register(t1);
Texture2D<float4> ReceiverCasterMask : register(t2);
Texture2D<float4> ResolvedShadow : register(t3);
RWTexture2D<float4> Composite : register(u0);
[numthreads(8,8,1)]
void CSContactComposite(uint3 id:SV_DispatchThreadID)
{
    uint w,h;Composite.GetDimensions(w,h);uint2 size=uint2(w,h);
    if(!extentValid(size)||any(id.xy>=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReceiverCasterMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedShadow.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 c=LinearBase.Load(int3(id.xy,0)),d=OwnedDirect.Load(int3(id.xy,0)),m=ReceiverCasterMask.Load(int3(id.xy,0)),s=ResolvedShadow.Load(int3(id.xy,0));
    if(!baseValid(c)){Composite[id.xy]=0.f;return;}
    uint4 raw=asuint(c);
    if(directValid(c,d)&&maskValid(m)&&m.x==1.f&&shadowValid(s))
    {
        [unroll] for(uint k=0u;k<3u;++k){float delta=d[k]*(1.f-s.x);if(delta>=MinPositiveNormal)raw[k]=asuint(max(0.f,asfloat(raw[k])-delta));}
    }
    Composite[id.xy]=asfloat(raw);
}
