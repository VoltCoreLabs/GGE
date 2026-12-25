// Original GGE, MIT. Current valid blocker required; no lingering old shadow.
#include "contact_common.hlsli"
cbuffer ContactResolve : register(b0)
{
    float4 Projection;
    float4 CurrentOriginWeight;
    float4 PreviousOrigin;
    uint4 ExtentHistory;
};
Texture2D<float4> FreshShadow : register(t0);
Texture2D<float4> CurrentBlocker : register(t1);
Texture2D<float> CurrentDepth : register(t2);
Texture2D<float4> CurrentNormal : register(t3);
Texture2D<float4> CurrentMask : register(t4);
Texture2D<float4> MotionStatus : register(t5);
Texture2D<float4> PreviousShadow : register(t6);
Texture2D<float4> PreviousBlocker : register(t7);
Texture2D<float> PreviousDepth : register(t8);
Texture2D<float4> PreviousNormal : register(t9);
Texture2D<float4> PreviousMask : register(t10);
RWTexture2D<float4> ResolvedShadow : register(u0);
RWTexture2D<float4> Diagnostic : register(u1);
bool reproj(uint2 current,out uint2 previous)
{
    previous=0u;uint2 size=ExtentHistory.xy;
    float d=CurrentDepth.Load(int3(current,0));float4 m=MotionStatus.Load(int3(current,0));
    if(!depthValid(d)||!all(isfinite(m))||m.z!=1.f||m.w!=4.f||any(abs(m.xy)>1.f))return false;
    precise float3 relative=reconstruct(current,size,d,Projection)+CurrentOriginWeight.xyz-PreviousOrigin.xyz;
    float2 proof;if(!projectPoint(relative,Projection,proof))return false;
    precise float2 uv=(float2(current)+.5f)/float2(size)+m.xy;
    if(any(uv<0.f)||any(uv>=1.f)||any(abs(proof-uv)*float2(size)>.125f))return false;
    precise float2 t=uv*float2(size),pt=proof*float2(size);previous=uint2(t);
    if(any(previous>=size)||any(previous!=uint2(pt)))return false;
    float pd=PreviousDepth.Load(int3(previous,0));float4 cm=CurrentMask.Load(int3(current,0)),pm=PreviousMask.Load(int3(previous,0));
    return depthValid(pd)&&sameDepth(relative.z,metricZ(pd,Projection))&&
        sameNormal(CurrentNormal.Load(int3(current,0)),PreviousNormal.Load(int3(previous,0)))&&
        maskValid(cm)&&maskValid(pm)&&all(cm==pm);
}
bool validHistory(){return ExtentHistory.z==1u&&ExtentHistory.w==0u&&projectionValid(Projection)&&
    all(isfinite(CurrentOriginWeight))&&all(abs(CurrentOriginWeight.xyz)<=1024.f)&&asuint(CurrentOriginWeight.w)==asuint(.625f)&&
    all(isfinite(PreviousOrigin))&&all(abs(PreviousOrigin.xyz)<=1024.f)&&rawZero(PreviousOrigin.w);}
[numthreads(8,8,1)]
void CSContactTemporal(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentHistory.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;FreshShadow.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentBlocker.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedShadow.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 fresh=FreshShadow.Load(int3(id.xy,0)),hit=CurrentBlocker.Load(int3(id.xy,0));
    ResolvedShadow[id.xy]=float4(1,0,0,0);Diagnostic[id.xy]=float4(0,-1,-1,0);
    if(!projectionValid(Projection)||!shadowValid(fresh)||!hitValid(hit,size)||all(hit.xy==float2(id.xy)))return;
    uint2 blocker=uint2(hit.xy);float d=CurrentDepth.Load(int3(id.xy,0)),bd=CurrentDepth.Load(int3(blocker,0));
    float4 n=CurrentNormal.Load(int3(id.xy,0)),m=CurrentMask.Load(int3(id.xy,0)),bn=CurrentNormal.Load(int3(blocker,0)),bm=CurrentMask.Load(int3(blocker,0));
    if(!depthValid(d)||!normalValid(n)||!maskValid(m)||m.x!=1.f||!depthValid(bd)||!normalValid(bn)||!maskValid(bm)||bm.y!=1.f||!sameDepth(hit.z,metricZ(bd,Projection)))return;
    if(orderedDot(n.xyz,reconstruct(id.xy,size,d,Projection))>=-.001f)return;
    ResolvedShadow[id.xy]=fresh;
    [branch] if(!validHistory())return;
    MotionStatus.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousShadow.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousBlocker.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    uint2 previous,pb;
    Diagnostic[id.xy]=float4(0,-1,-1,1);
    if(!reproj(id.xy,previous))return;
    Diagnostic[id.xy]=float4(0,-1,-1,2);
    if(!reproj(blocker,pb))return;
    Diagnostic[id.xy]=float4(0,-1,-1,3);
    float4 old=PreviousShadow.Load(int3(previous,0)),oh=PreviousBlocker.Load(int3(previous,0));
    float pd=PreviousDepth.Load(int3(pb,0));
    if(all(previous==pb)||!shadowValid(old)||!hitValid(oh,size)||any(uint2(oh.xy)!=pb)||
        abs(old.x-fresh.x)>.25f||abs(old.y-fresh.y)>.25f||!depthValid(pd)||!sameDepth(oh.z,metricZ(pd,Projection)))return;
    float z=metricZ(d,Projection),lo=fresh.x,hi=fresh.x;
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx)
    {
        int2 q=int2(id.xy)+int2(dx,dy);if(any(q<0)||any(q>=int2(size)))continue;
        float4 qs=FreshShadow.Load(int3(q,0)),qh=CurrentBlocker.Load(int3(q,0));
        float qd=CurrentDepth.Load(int3(q,0));float4 qn=CurrentNormal.Load(int3(q,0)),qm=CurrentMask.Load(int3(q,0));
        if(!shadowValid(qs)||!hitValid(qh,size)||all(qh.xy==float2(q))||!depthValid(qd)||!sameDepth(z,metricZ(qd,Projection))||!sameNormal(n,qn)||!maskValid(qm)||any(m!=qm))continue;
        if(orderedDot(qn.xyz,reconstruct(uint2(q),size,qd,Projection))>=-.001f)continue;
        uint2 qb=uint2(qh.xy);float bqd=CurrentDepth.Load(int3(qb,0));float4 qbn=CurrentNormal.Load(int3(qb,0)),qbm=CurrentMask.Load(int3(qb,0));
        if(!maskValid(qbm)||any(bm!=qbm)||!sameNormal(bn,qbn)||!depthValid(bqd)||!sameDepth(qh.z,metricZ(bqd,Projection))||!sameDepth(hit.z,qh.z))continue;
        lo=min(lo,qs.x);hi=max(hi,qs.x);
    }}
    float bounded=clamp(old.x,lo,hi);
    ResolvedShadow[id.xy]=float4(bounded==fresh.x?fresh.x:lerp(fresh.x,bounded,CurrentOriginWeight.w),fresh.yzw);
    Diagnostic[id.xy]=float4(CurrentOriginWeight.w,float2(previous),4);
}
