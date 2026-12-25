// Original GGE, MIT. Explicit owned unreflected base; straight alpha preserved.
#include "ssr_common.hlsli"
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedMaterial : register(t1);
Texture2D<float4> ResolvedReflection : register(t2);
RWTexture2D<float4> Composite : register(u0);
[numthreads(8,8,1)]
void CSSsrComposite(uint3 id:SV_DispatchThreadID)
{
    uint w,h;Composite.GetDimensions(w,h);uint2 size=uint2(w,h);
    if(!validExtent(size)||any(id.xy>=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 c=LinearBase.Load(int3(id.xy,0)),m=OwnedMaterial.Load(int3(id.xy,0)),r=ResolvedReflection.Load(int3(id.xy,0));
    if(!colorValid(c)){Composite[id.xy]=0.f;return;}
    if(!materialValid(m)||m.x>=.9f||m.y==0.f||!reflectionValid(r)){Composite[id.xy]=c;return;}
    Composite[id.xy]=float4(lerp(c.rgb,r.rgb,m.y*r.a),c.a);
}
