// Original GGE, MIT. Independent current-supported diffuse/skylight histories.
#include "diffuse_common.hlsli"
cbuffer DiffuseResolve : register(b0)
{
    float4 Projection;
    float4 CurrentOriginWeight;
    float4 PreviousOrigin;
    uint4 ExtentHistory; // extent, history 0/1, lane mask 1=G03,2=G04,3=both
};
Texture2D<float4> FreshBounce : register(t0);
Texture2D<float4> FreshSky : register(t1);
Texture2D<float> CurrentDepth : register(t2);
Texture2D<float4> CurrentNormal : register(t3);
Texture2D<float4> CurrentAlbedo : register(t4);
Texture2D<float4> MotionStatus : register(t5);
Texture2D<float4> PreviousBounce : register(t6);
Texture2D<float4> PreviousSky : register(t7);
Texture2D<float> PreviousDepth : register(t8);
Texture2D<float4> PreviousNormal : register(t9);
Texture2D<float4> PreviousAlbedo : register(t10);
RWTexture2D<float4> ResolvedBounce : register(u0);
RWTexture2D<float4> ResolvedSky : register(u1);
RWTexture2D<float4> Diagnostic : register(u2); // prior receiver xy, per-lane reason 0..4
bool validHistory(){return ExtentHistory.z==1u&&ExtentHistory.w>=1u&&ExtentHistory.w<=3u&&projectionValid(Projection)&&
    all(isfinite(CurrentOriginWeight))&&all(abs(CurrentOriginWeight.xyz)<=1024.f)&&CurrentOriginWeight.w>0.f&&CurrentOriginWeight.w<=.625f&&
    all(isfinite(PreviousOrigin))&&all(abs(PreviousOrigin.xyz)<=1024.f)&&PreviousOrigin.w==0.f;}
float4 laneResolve(float4 fresh,float4 old,float3 lo,float3 hi,out float reason)
{
    reason=0.f;if(!lit(fresh))return fresh;
    reason=3.f;precise float3 delta=abs(old.rgb-fresh.rgb);
    if(!lit(old)||abs(old.a-fresh.a)>8.f||any(delta>max(.025f,.35f*fresh.rgb)))return fresh;
    float3 bounded=clamp(old.rgb,lo,hi);reason=4.f;
    return float4(all(bounded==fresh.rgb)?fresh.rgb:lerp(fresh.rgb,bounded,CurrentOriginWeight.w),fresh.a);
}
[numthreads(8,8,1)]
void CSDiffuseTemporal(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentHistory.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;FreshBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float d=CurrentDepth.Load(int3(id.xy,0));float4 n=CurrentNormal.Load(int3(id.xy,0)),a=CurrentAlbedo.Load(int3(id.xy,0));
    bool receiver=depthValid(d)&&normalValid(n)&&albedoValid(a)&&projectionValid(Projection);
    precise float3 current=0.f;
    if(receiver){current=reconstruct(id.xy,size,d,Projection);receiver=orderedDot(n.xyz,current)<-.001f;}
    float4 bounce=FreshBounce.Load(int3(id.xy,0)),sky=FreshSky.Load(int3(id.xy,0));
    if(ExtentHistory.w>3u||!receiver||(ExtentHistory.w&1u)==0u||!layerValid(bounce))bounce=0.f;
    if(ExtentHistory.w>3u||!receiver||(ExtentHistory.w&2u)==0u||!layerValid(sky))sky=0.f;
    ResolvedBounce[id.xy]=bounce;ResolvedSky[id.xy]=sky;Diagnostic[id.xy]=float4(-1,-1,0,0);
    [branch] if((!lit(bounce)&&!lit(sky))||!validHistory())return;
    MotionStatus.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float2 active=float2(lit(bounce)?1.f:0.f,lit(sky)?1.f:0.f);
    Diagnostic[id.xy]=float4(-1,-1,active);
    float4 motion=MotionStatus.Load(int3(id.xy,0));
    if(!all(isfinite(motion))||motion.z!=1.f||motion.w!=4.f||any(abs(motion.xy)>1.f))return;
    precise float3 relative=current+CurrentOriginWeight.xyz-PreviousOrigin.xyz;
    float2 proof;if(!projectPoint(relative,Projection,proof))return;
    precise float2 uv=(float2(id.xy)+.5f)/float2(size)+motion.xy;
    if(any(uv<0.f)||any(uv>=1.f)||any(abs(proof-uv)*float2(size)>.125f))return;
    precise float2 t=uv*float2(size),pt=proof*float2(size);uint2 previous=uint2(t);
    if(any(previous>=size)||any(previous!=uint2(pt)))return;
    Diagnostic[id.xy]=float4(-1,-1,active*2.f);
    float pd=PreviousDepth.Load(int3(previous,0));float4 pn=PreviousNormal.Load(int3(previous,0)),pa=PreviousAlbedo.Load(int3(previous,0));
    if(!depthValid(pd)||!sameDepth(relative.z,metricZ(pd,Projection))||!sameNormal(n,pn)||!albedoValid(pa)||any(a!=pa))return;
    float3 blo=bounce.rgb,bhi=bounce.rgb,slo=sky.rgb,shi=sky.rgb;
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx)
    {
        int2 q=int2(id.xy)+int2(dx,dy);if(any(q<0)||any(q>=int2(size)))continue;
        float qd=CurrentDepth.Load(int3(q,0));float4 qn=CurrentNormal.Load(int3(q,0)),qa=CurrentAlbedo.Load(int3(q,0));
        if(!depthValid(qd)||!sameDepth(current.z,metricZ(qd,Projection))||!sameNormal(n,qn)||any(a!=qa))continue;
        if(orderedDot(qn.xyz,reconstruct(uint2(q),size,qd,Projection))>=-.001f)continue;
        float4 b=FreshBounce.Load(int3(q,0)),s=FreshSky.Load(int3(q,0));
        if(lit(b)){blo=min(blo,b.rgb);bhi=max(bhi,b.rgb);}
        if(lit(s)){slo=min(slo,s.rgb);shi=max(shi,s.rgb);}
    }}
    float br,sr;
    ResolvedBounce[id.xy]=laneResolve(bounce,PreviousBounce.Load(int3(previous,0)),blo,bhi,br);
    ResolvedSky[id.xy]=laneResolve(sky,PreviousSky.Load(int3(previous,0)),slo,shi,sr);
    Diagnostic[id.xy]=float4(float2(previous),br,sr);
}
