// Original GGE, MIT. One bounded reflection ray per explicit owned material pixel.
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
RWTexture2D<float4> FreshReflection : register(u0); // HDR reflected RGB, confidence
RWTexture2D<float4> CurrentHit : register(u1); // discrete screen texel xy, sampled metric z, valid
bool raySample(float3 origin,float3 direction,float t,out uint2 ip,out float delta,out float z,out float2 uv)
{
    ip=0u;delta=0.f;z=0.f;uv=0.f;
    precise float3 p=origin+direction*t;
    if(!projectPoint(p,Projection,uv))return false;
    precise float2 texel=uv*float2(ExtentSteps.xy);
    ip=uint2(texel);
    if(any(ip>=ExtentSteps.xy))return false;
    float d=DeviceDepth.Load(int3(ip,0));if(!validDepth(d))return false;
    z=metricZ(d,Projection);precise float q=p.z-z;delta=q;
    return all(isfinite(float2(delta,z)));
}
[numthreads(8,8,1)]
void CSSsrTrace(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!validExtent(size)||any(id.xy>=size))return;
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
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
    if(!raySample(origin,ray,0.f,ip,last,z,uv))return;
    precise float stride=Metric.x/float(ExtentSteps.z);float prevT=0.f;
    [loop] for(uint step=1u;step<=64u;++step)
    {
        if(step>ExtentSteps.z)break;
        precise float t=float(step)*stride;float delta;
        if(!raySample(origin,ray,t,ip,delta,z,uv))return; // do not invent offscreen/sky
        if(last<0.f&&delta>=0.f&&any(ip!=id.xy))
        {
            float lo=prevT,hi=t;
            [unroll] for(uint refine=0u;refine<5u;++refine)
            {
                precise float mid=(lo+hi)*.5f;
                if(!raySample(origin,ray,mid,ip,delta,z,uv))return;
                if(delta>=0.f)hi=mid;else lo=mid;
            }
            if(!raySample(origin,ray,hi,ip,delta,z,uv))return;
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
