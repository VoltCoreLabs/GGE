// Original GGE, MIT. Owned static world geometry and camera-translation history only.
#include "ao_common.hlsli"
cbuffer AoResolve : register(b0)
{
    float4 PreviousProjection; // near, far, tanX/Y, same forward depth convention
    float4 CurrentOriginWeight; // world xyz, bounded history weight
    float4 PreviousOrigin; // world xyz, reserved zero
    uint4 ExtentHistory; // extent xy, z history admission, w reserved zero
};
Texture2D<float4> FreshAo : register(t0);
Texture2D<float4> CurrentPosition : register(t1);
Texture2D<float4> CurrentNormal : register(t2);
Texture2D<float4> MotionStatus : register(t3); // prevUV-currentUV, valid=1, reason=4
Texture2D<float4> PreviousAo : register(t4);
Texture2D<float> PreviousDepth : register(t5);
Texture2D<float4> PreviousNormal : register(t6);
RWTexture2D<float4> ResolvedAo : register(u0);
RWTexture2D<float4> Diagnostic : register(u1); // weight, previous x/y, reason 0..4
bool validHistory()
{
    return ExtentHistory.z==1u&&ExtentHistory.w==0u&&validProjection(PreviousProjection)&&
        all(isfinite(CurrentOriginWeight))&&all(abs(CurrentOriginWeight.xyz)<=1024.f)&&
        CurrentOriginWeight.w>0.f&&CurrentOriginWeight.w<=.8f&&all(isfinite(PreviousOrigin))&&
        all(abs(PreviousOrigin.xyz)<=1024.f)&&PreviousOrigin.w==0.f;
}
[numthreads(8,8,1)]
void CSAoTemporal(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentHistory.xy;
    if(any(id.xy>=size)||any(size==0u)||any(size>4096u)||size.x*size.y>262144u)return;
    uint w,h;FreshAo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentPosition.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedAo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 fresh=FreshAo.Load(int3(id.xy,0));
    float4 viewPoint=CurrentPosition.Load(int3(id.xy,0)), n=CurrentNormal.Load(int3(id.xy,0));
    if(!validAo(fresh)||!validPoint(viewPoint)||!validNormal(n))fresh=float4(1,0,0,0);
    ResolvedAo[id.xy]=fresh;Diagnostic[id.xy]=float4(0,-1,-1,0);
    [branch] if(!validHistory())return; // optional prior SRVs are null when not admitted
    MotionStatus.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousAo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PreviousNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 motion=MotionStatus.Load(int3(id.xy,0));
    Diagnostic[id.xy]=float4(0,-1,-1,1);
    if(!validAo(fresh)||!validPoint(viewPoint)||!validNormal(n)||!all(isfinite(motion))||
       motion.z!=1.f||motion.w!=4.f||any(abs(motion.xy)>1.f))return;
    precise float3 oldPoint=viewPoint.xyz+CurrentOriginWeight.xyz-PreviousOrigin.xyz;
    Diagnostic[id.xy]=float4(0,-1,-1,2);
    if(!all(isfinite(oldPoint))||oldPoint.z<PreviousProjection.x||oldPoint.z>=PreviousProjection.y)return;
    precise float2 uv=(float2(id.xy)+.5f)/float2(size)+motion.xy;
    precise float2 projected=oldPoint.xy/(oldPoint.z*PreviousProjection.zw)*float2(.5f,-.5f)+.5f;
    precise float2 uvDeltaPixels=abs(uv-projected)*float2(size);
    if(!all(isfinite(uv))||!all(isfinite(projected))||any(uv<0.f)||any(uv>=1.f)||any(projected<0.f)||any(projected>=1.f)||
       any(uvDeltaPixels>.125f))return;
    precise float2 priorTexel=uv*float2(size),proofTexel=projected*float2(size);
    uint2 previous=uint2(priorTexel);uint2 proof=uint2(proofTexel);
    if(any(previous>=size)||any(previous!=proof))return; // ambiguous nearest pixel is fresh
    float d=PreviousDepth.Load(int3(previous,0));float4 pn=PreviousNormal.Load(int3(previous,0));
    float4 old=PreviousAo.Load(int3(previous,0));
    Diagnostic[id.xy]=float4(0,-1,-1,3);
    if(!validDepth(d)||!validNormal(pn)||!validAo(old))return;
    precise float depthError=metricZ(d,PreviousProjection)-oldPoint.z;
    precise float visibilityDelta=old.x-fresh.x;
    if(dotOrdered(n.xyz,pn.xyz)<.92f||abs(depthError)>max(.025f,.02f*oldPoint.z)||abs(visibilityDelta)>.25f)return;
    // Current same-surface neighbourhood clamp. No color history and no cross-depth blur.
    float lo=fresh.x,hi=fresh.x;
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx){
        int2 q=int2(id.xy)+int2(dx,dy);if(any(q<0)||any(q>=int2(size)))continue;
        float4 qp=CurrentPosition.Load(int3(q,0)),qn=CurrentNormal.Load(int3(q,0)),qa=FreshAo.Load(int3(q,0));
        precise float neighborDepthDelta=qp.z-viewPoint.z;
        if(!validPoint(qp)||!validNormal(qn)||!validAo(qa)||dotOrdered(n.xyz,qn.xyz)<.92f||
           abs(neighborDepthDelta)>max(.025f,.02f*viewPoint.z))continue;
        lo=min(lo,qa.x);hi=max(hi,qa.x);
    }}
    float boundedOld=clamp(old.x,lo,hi);
    float visibility=boundedOld==fresh.x?fresh.x:lerp(fresh.x,boundedOld,CurrentOriginWeight.w);
    ResolvedAo[id.xy]=float4(clamp(visibility,MinVisibility,1.f),fresh.yzw);
    Diagnostic[id.xy]=float4(CurrentOriginWeight.w,float2(previous),4);
}
