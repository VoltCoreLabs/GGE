// Original GGE, MIT. Conservative discrete Hi-Z acceleration of the owned SSR trace.
// Unproven candidates always execute the unchanged original D32 ray sample.
#include "ssr_common.hlsli"
cbuffer SsrFrame : register(b0)
{
    float4 Projection;
    float4 Metric; // max trace distance metres, thickness metres, strength, reserved zero
    uint4 ExtentSteps; // width height 16/32/64 coarse steps and exactly 5 refinement steps
};
Texture2D<float> DeviceDepth : register(t0);
Texture2D<float4> WorldNormal : register(t1);
Texture2D<float4> OwnedMaterial : register(t2); // roughness, reflectivity, valid, reserved
Texture2D<float4> LinearBase : register(t3);
Texture2D<float4> Range2 : register(t4);
Texture2D<float4> Range4 : register(t5);
Texture2D<float4> Range8 : register(t6);
RWTexture2D<float4> FreshReflection : register(u0); // HDR reflected RGB, confidence
RWTexture2D<float4> CurrentHit : register(u1); // discrete screen texel xy, sampled metric z, valid
RWTexture2D<float4> TraceCounts : register(u2); // omitted D32 loads, hierarchy probes, actual ray D32 loads, reserved zero
bool raySample(float3 origin,float3 direction,float t,out uint2 ip,out float delta,out float z,out float2 uv,inout uint loads)
{
    ip=0u;delta=0.f;z=0.f;uv=0.f;
    precise float3 p=origin+direction*t;
    if(!projectPoint(p,Projection,uv))return false;
    precise float2 texel=uv*float2(ExtentSteps.xy);
    ip=uint2(texel);
    if(any(ip>=ExtentSteps.xy))return false;
    loads++;float d=DeviceDepth.Load(int3(ip,0));if(!validDepth(d))return false;
    z=metricZ(d,Projection);precise float q=p.z-z;delta=q;
    return all(isfinite(float2(delta,z)));
}
// Exactly the original coarse projection/texel math at every prospective omitted
// step. No endpoint-only interpolation, endpoint rounding, or inferred offscreen
// depth. A group never skips a positive/crossing sample.
bool proveNegativeGroup(float3 origin,float3 direction,float stride,uint first,uint span,inout uint probes,out float endT)
{
    uint2 tile=0u;float maxZ=0.f;endT=0.f;
    [loop] for(uint j=0u;j<span;++j)
    {
        precise float t=float(first+j)*stride;
        precise float3 p=origin+direction*t;
        float2 uv;if(!projectPoint(p,Projection,uv))return false;
        precise float2 texel=uv*float2(ExtentSteps.xy);
        uint2 ip=uint2(texel);
        if(any(ip>=ExtentSteps.xy))return false;
        uint2 current=ip/span;
        if(j==0u)tile=current;else if(any(current!=tile))return false;
        maxZ=max(maxZ,p.z);endT=t;
    }
    uint2 edge=min(uint2(span,span),ExtentSteps.xy-tile*span);
    float footprint=float(edge.x*edge.y);
    float4 cell;
    probes++;
    if(span==8u)cell=Range8.Load(int3(tile,0));
    else if(span==4u)cell=Range4.Load(int3(tile,0));
    else cell=Range2.Load(int3(tile,0));
    // The sealed seed uses the same precise metric-Z arithmetic; full valid
    // count means EVERY original depth sample in this true tile was valid.
    // Extra strict metric guard leaves an intentionally wide rounding margin
    // (including binary32 division/denominator error for the bounded projection).
    precise float margin=max(.004f,maxZ*.005f);
    precise float ceiling=maxZ+margin;
    return all(isfinite(cell))&&cell.x>ceiling&&cell.y>=cell.x&&
        cell.z==footprint&&cell.w==footprint;
}
void trace(uint3 id,inout uint skipped,inout uint probes,inout uint loads)
{
    uint2 size=ExtentSteps.xy;if(!validExtent(size)||any(id.xy>=size))return;
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Range2.GetDimensions(w,h);if(any(uint2(w,h)!=(size+1u)/2u))return;
    Range4.GetDimensions(w,h);if(any(uint2(w,h)!=(size+3u)/4u))return;
    Range8.GetDimensions(w,h);if(any(uint2(w,h)!=(size+7u)/8u))return;
    FreshReflection[id.xy]=0.f;CurrentHit[id.xy]=0.f;
    if(!validProjection(Projection)||!all(isfinite(Metric))||Metric.x<1.f||Metric.x>12.f||Metric.y<.025f||Metric.y>.5f||
       Metric.z<0.f||Metric.z>1.f||Metric.w!=0.f||ExtentSteps.w!=5u||
       !(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)||Metric.z==0.f)return;
    float d=DeviceDepth.Load(int3(id.xy,0));float4 n=WorldNormal.Load(int3(id.xy,0));float4 m=OwnedMaterial.Load(int3(id.xy,0));
    if(!validDepth(d)||!normalValid(n)||!materialValid(m)||m.x>=.9f||m.y==0.f||!colorValid(LinearBase.Load(int3(id.xy,0))))return;
    precise float3 viewPoint=pointAt(id.xy,size,d,Projection);
    precise float3 incident=viewPoint/sqrt(orderedDot(viewPoint,viewPoint));
    precise float facing=orderedDot(n.xyz,incident);if(facing>=-.05f)return;
    precise float3 ray=incident-n.xyz*(2.f*facing);
    precise float3 origin=viewPoint+n.xyz*.06f;
    uint2 ip;float last,z;float2 uv;
    if(!raySample(origin,ray,0.f,ip,last,z,uv,loads))return;
    precise float stride=Metric.x/float(ExtentSteps.z);float prevT=0.f;
    [loop] for(uint step=1u;step<=64u;++step)
    {
        if(step>ExtentSteps.z)break;
        // Try largest bounded group first. All candidate discrete samples are
        // projected exactly; the skipped suffix is known strictly negative.
        // Old crossing logic consumes only the previous sign and exact t.
        uint remaining=ExtentSteps.z-step+1u;
        uint span=8u;bool omitted=false;float endT;
        [loop] for(uint attempt=0u;attempt<3u;++attempt)
        {
            if(span<=remaining)
            {
                if(proveNegativeGroup(origin,ray,stride,step,span,probes,endT))
                {
                    skipped+=span;step+=span-1u;last=-1.f;prevT=endT;omitted=true;break;
                }
            }
            span/=2u;
        }
        if(omitted)continue;
        precise float t=float(step)*stride;float delta;
        if(!raySample(origin,ray,t,ip,delta,z,uv,loads))return; // do not invent offscreen/sky
        if(last<0.f&&delta>=0.f&&any(ip!=id.xy))
        {
            float lo=prevT,hi=t;
            [unroll] for(uint refine=0u;refine<5u;++refine)
            {
                precise float mid=(lo+hi)*.5f;
                if(!raySample(origin,ray,mid,ip,delta,z,uv,loads))return;
                if(delta>=0.f)hi=mid;else lo=mid;
            }
            if(!raySample(origin,ray,hi,ip,delta,z,uv,loads))return;
            float4 hn=WorldNormal.Load(int3(ip,0));float4 color=LinearBase.Load(int3(ip,0));
            if(all(ip==id.xy)||hi<.12f||delta>Metric.y||!normalValid(hn)||orderedDot(hn.xyz,ray)>=-.05f||!colorValid(color))return;
            float2 border=min(uv,1.f-uv)*float2(size)/3.f;
            float edge=saturate(min(border.x,border.y));float sharp=1.f-m.x;
            float confidence=edge*sharp*sharp*Metric.z;
            if(confidence<=0.f)return;
            FreshReflection[id.xy]=float4(color.rgb,confidence);
            CurrentHit[id.xy]=float4(float2(ip),z,1.f);return;
        }
        last=delta;prevT=t;
    }
}

[numthreads(8,8,1)]
void CSSsrHierarchyTrace(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;uint w,h;TraceCounts.GetDimensions(w,h);
    if(!validExtent(size)||any(id.xy>=size)||any(uint2(w,h)!=size))return;
    uint skipped=0u,probes=0u,loads=0u;
    trace(id,skipped,probes,loads);
    TraceCounts[id.xy]=float4(float(skipped),float(probes),float(loads),0.f);
}
