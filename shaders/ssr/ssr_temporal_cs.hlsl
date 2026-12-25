// Original GGE, MIT. Current hit required; no previous contribution to a fresh miss.
#include "ssr_common.hlsli"
cbuffer SsrResolve : register(b0)
{
    float4 Projection;
    float4 CurrentOriginWeight;
    float4 PreviousOrigin;
    uint4 ExtentHistory;
};
Texture2D<float4> FreshReflection : register(t0);
Texture2D<float4> CurrentHit : register(t1);
Texture2D<float> CurrentDepth : register(t2);
Texture2D<float4> CurrentNormal : register(t3);
Texture2D<float4> CurrentMaterial : register(t4);
Texture2D<float4> MotionStatus : register(t5);
Texture2D<float4> PreviousReflection : register(t6);
Texture2D<float4> PreviousHit : register(t7);
Texture2D<float> PreviousDepth : register(t8);
Texture2D<float4> PreviousNormal : register(t9);
Texture2D<float4> PreviousMaterial : register(t10);
RWTexture2D<float4> ResolvedReflection : register(u0);
RWTexture2D<float4> Diagnostic : register(u1);
bool reproj(uint2 current,out uint2 previous)
{
    previous=0u;uint2 size=ExtentHistory.xy;
    float d=CurrentDepth.Load(int3(current,0));float4 m=MotionStatus.Load(int3(current,0));
    if(!validDepth(d)||!all(isfinite(m))||m.z!=1.f||m.w!=4.f||any(abs(m.xy)>1.f))return false;
    precise float3 prev=pointAt(current,size,d,Projection)+CurrentOriginWeight.xyz-PreviousOrigin.xyz;
    float2 proof;if(!projectPoint(prev,Projection,proof))return false;
    precise float2 uv=(float2(current)+.5f)/float2(size)+m.xy;
    if(any(uv<0.f)||any(uv>=1.f)||any(abs(proof-uv)*float2(size)>.125f))return false;
    precise float2 uvTexel=uv*float2(size),proofTexel=proof*float2(size);
    previous=uint2(uvTexel);
    if(any(previous>=size)||any(previous!=uint2(proofTexel)))return false;
    float oldD=PreviousDepth.Load(int3(previous,0));
    float4 cm=CurrentMaterial.Load(int3(current,0));float4 pm=PreviousMaterial.Load(int3(previous,0));
    return validDepth(oldD)&&sameDepth(prev.z,metricZ(oldD,Projection))&&
        sameNormal(CurrentNormal.Load(int3(current,0)),PreviousNormal.Load(int3(previous,0)))&&
        materialValid(cm)&&materialValid(pm)&&all(cm==pm);
}
bool validHistory(){return ExtentHistory.z==1u&&ExtentHistory.w==0u&&validProjection(Projection)&&
    all(isfinite(CurrentOriginWeight))&&all(abs(CurrentOriginWeight.xyz)<=1024.f)&&CurrentOriginWeight.w>0.f&&CurrentOriginWeight.w<=.625f&&
    all(isfinite(PreviousOrigin))&&all(abs(PreviousOrigin.xyz)<=1024.f)&&PreviousOrigin.w==0.f;}
[numthreads(8,8,1)]
void CSSsrTemporal(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentHistory.xy;if(!validExtent(size)||any(id.xy>=size))return;
    uint w,h;FreshReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 fresh=FreshReflection.Load(int3(id.xy,0)),hit=CurrentHit.Load(int3(id.xy,0));
    if(!reflectionValid(fresh)||!hitValid(hit,size)||all(hit.xy==float2(id.xy)))fresh=0.f;
    ResolvedReflection[id.xy]=fresh;Diagnostic[id.xy]=float4(0,-1,-1,0);
    [branch] if(fresh.a==0.f||!validHistory())return;
    MotionStatus.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    uint2 oldReceiver,oldHit;uint2 currentHit=uint2(hit.xy);
    Diagnostic[id.xy]=float4(0,-1,-1,1);
    if(!reproj(id.xy,oldReceiver))return;
    Diagnostic[id.xy]=float4(0,-1,-1,2);
    if(!reproj(currentHit,oldHit))return;
    Diagnostic[id.xy]=float4(0,-1,-1,3);
    float4 a=PreviousReflection.Load(int3(oldReceiver,0));float4 ph=PreviousHit.Load(int3(oldReceiver,0));
    float cd=CurrentDepth.Load(int3(currentHit,0)),pd=PreviousDepth.Load(int3(oldHit,0));
    precise float3 illuminationDelta=abs(a.rgb-fresh.rgb);
    if(all(oldHit==oldReceiver)||!reflectionValid(a)||!hitValid(ph,size)||any(uint2(ph.xy)!=oldHit)||
        any(illuminationDelta>max(.125f,.35f*fresh.rgb))||
        !validDepth(cd)||!validDepth(pd)||!sameDepth(hit.z,metricZ(cd,Projection))||!sameDepth(ph.z,metricZ(pd,Projection)))return;
    float d=CurrentDepth.Load(int3(id.xy,0));float4 n=CurrentNormal.Load(int3(id.xy,0)),m=CurrentMaterial.Load(int3(id.xy,0));
    float z=metricZ(d,Projection);float3 lo=fresh.rgb,hi=fresh.rgb;
    float4 hitN=CurrentNormal.Load(int3(currentHit,0));
    float4 hitMaterial=CurrentMaterial.Load(int3(currentHit,0));
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx)
    {
        int2 q=int2(id.xy)+int2(dx,dy);if(any(q<0)||any(q>=int2(size)))continue;
        float4 qa=FreshReflection.Load(int3(q,0)),qh=CurrentHit.Load(int3(q,0));
        float qd=CurrentDepth.Load(int3(q,0));float4 qn=CurrentNormal.Load(int3(q,0)),qm=CurrentMaterial.Load(int3(q,0));
        if(!reflectionValid(qa)||!hitValid(qh,size)||all(qh.xy==float2(q))||!validDepth(qd)||!sameDepth(z,metricZ(qd,Projection))||
            !sameNormal(n,qn)||any(m!=qm))continue;
        uint2 qHit=uint2(qh.xy);
        float4 qHitMaterial=CurrentMaterial.Load(int3(qHit,0));float qHitDepth=CurrentDepth.Load(int3(qHit,0));
        if(!materialValid(hitMaterial)||!materialValid(qHitMaterial)||any(hitMaterial!=qHitMaterial)||
            !validDepth(qHitDepth)||!sameDepth(qh.z,metricZ(qHitDepth,Projection))||
            !sameNormal(hitN,CurrentNormal.Load(int3(qHit,0)))||!sameDepth(hit.z,qh.z))continue;
        lo=min(lo,qa.rgb);hi=max(hi,qa.rgb);
    }}
    float3 bounded=clamp(a.rgb,lo,hi);
    ResolvedReflection[id.xy]=float4(all(bounded==fresh.rgb)?fresh.rgb:lerp(fresh.rgb,bounded,CurrentOriginWeight.w),fresh.a);
    Diagnostic[id.xy]=float4(CurrentOriginWeight.w,float2(oldReceiver),4);
}
