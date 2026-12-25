// Original GGE, MIT. One directional shadow ray from actual qualified receiver.
#include "contact_common.hlsli"
cbuffer ContactFrame : register(b0)
{
    float4 Projection;
    float4 LightStrength; // normalized world toward-light xyz + strength
    float4 Metric; // max distance and thickness metres, two reserved zero
    uint4 ExtentSteps; // width, height, 16/32/64 coarse, exactly 4 refinement
};
Texture2D<float> DeviceDepth : register(t0);
Texture2D<float4> WorldNormal : register(t1);
Texture2D<float4> ReceiverCasterMask : register(t2);
Texture2D<float4> OwnedDirect : register(t3);
Texture2D<float4> LinearBase : register(t4);
RWTexture2D<float4> FreshShadow : register(u0);
RWTexture2D<float4> CurrentBlocker : register(u1);
RWTexture2D<float4> TraceDiagnostic : register(u2);
struct Sample{uint2 pixel;float depth;float delta;float4 n;float4 mask;float t;};
bool sampleRay(float3 origin,float t,out Sample s)
{
    s.pixel=0u;s.depth=0.f;s.delta=0.f;s.n=0.f;s.mask=0.f;s.t=t;
    precise float3 q=origin+LightStrength.xyz*t;float2 uv;
    if(!projectPoint(q,Projection,uv))return false;
    precise float2 texel=uv*float2(ExtentSteps.xy);s.pixel=uint2(texel);
    if(any(s.pixel>=ExtentSteps.xy))return false;
    float d=DeviceDepth.Load(int3(s.pixel,0));if(!depthValid(d))return false;
    s.depth=metricZ(d,Projection);precise float diff=q.z-s.depth;s.delta=diff;
    s.n=WorldNormal.Load(int3(s.pixel,0));s.mask=ReceiverCasterMask.Load(int3(s.pixel,0));
    return isfinite(s.depth)&&isfinite(s.delta);
}
bool candidate(Sample s,uint2 receiver){return any(s.pixel!=receiver)&&maskValid(s.mask)&&s.mask.y==1.f&&normalValid(s.n);}
bool sameCaster(Sample a,Sample b)
{
    return maskValid(a.mask)&&all(a.mask==b.mask)&&a.mask.y==1.f&&normalValid(a.n)&&normalValid(b.n)&&
        orderedDot(a.n.xyz,b.n.xyz)>=.95f&&abs(a.depth-b.depth)<=max(.025f,abs(a.depth)*.01f)&&all(abs(int2(a.pixel)-int2(b.pixel))<=1);
}
[numthreads(8,8,1)]
void CSContactTrace(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReceiverCasterMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshShadow.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentBlocker.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    TraceDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshShadow[id.xy]=float4(1,0,0,0);CurrentBlocker[id.xy]=0.f;TraceDiagnostic[id.xy]=0.f;
    if(!projectionValid(Projection)||!all(isfinite(LightStrength))||any(abs(LightStrength.xyz)>1.f)||
        abs(orderedDot(LightStrength.xyz,LightStrength.xyz)-1.f)>1e-4f||!rawNN1(LightStrength.w)||LightStrength.w>1.f||LightStrength.w<MinPositiveNormal||
        !all(isfinite(Metric))||Metric.x<.25f||Metric.x>3.f||Metric.y<.015f||Metric.y>.25f||!rawZero(Metric.z)||!rawZero(Metric.w)||
        !(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)||ExtentSteps.w!=4u)return;
    float d=DeviceDepth.Load(int3(id.xy,0));float4 n=WorldNormal.Load(int3(id.xy,0)),m=ReceiverCasterMask.Load(int3(id.xy,0));
    float4 light=OwnedDirect.Load(int3(id.xy,0)),base=LinearBase.Load(int3(id.xy,0));
    if(!depthValid(d)||!normalValid(n)||!maskValid(m)||m.x!=1.f||!directValid(base,light)||!any(light.rgb>=MinPositiveNormal))return;
    precise float3 center=reconstruct(id.xy,size,d,Projection);
    if(orderedDot(n.xyz,center)>=-.001f||orderedDot(n.xyz,LightStrength.xyz)<=.01f)return;
    precise float3 origin=center+n.xyz*.04f;
    Sample prev;if(!sampleRay(origin,0.f,prev))return;
    uint refined=0u;
    [loop] for(uint step=1u;step<=64u;++step)
    {
        if(step>ExtentSteps.z)break;
        precise float t=float(step)*Metric.x/float(ExtentSteps.z);
        TraceDiagnostic[id.xy]=float4(float(step),float(refined),0.f,0.f);
        Sample now;if(!sampleRay(origin,t,now))return;
        if(any(now.pixel!=id.xy)&&now.delta>=0.f&&(!maskValid(now.mask)||!normalValid(now.n)))return;
        Sample hit=now;
        bool zeroCross=(prev.delta<0.f)!=(now.delta<0.f);
        bool bandCross=prev.delta>Metric.y&&now.delta>=0.f&&now.delta<=Metric.y;
        if(candidate(prev,id.xy)&&candidate(now,id.xy)&&sameCaster(prev,now)&&(zeroCross||bandCross))
        {
            float threshold=zeroCross?0.f:Metric.y;
            Sample a=prev,b=now;
            [unroll] for(uint r=0u;r<4u;++r)
            {
                refined++;TraceDiagnostic[id.xy]=float4(float(step),float(refined),0.f,0.f);
                precise float midT=(a.t+b.t)*.5f;Sample mid;
                if(!sampleRay(origin,midT,mid)||!candidate(mid,id.xy)||!sameCaster(prev,mid))return;
                if((mid.delta<threshold)==(a.delta<threshold))a=mid;else b=mid;
            }
            if(zeroCross){if(a.delta>=0.f)hit=a;else hit=b;}
            else if(a.delta<=Metric.y)hit=a;else hit=b;
        }
        if(candidate(hit,id.xy)&&hit.t>=.08f&&hit.delta>=0.f&&hit.delta<=Metric.y)
        {
            precise float radial=saturate(1.f-hit.t/Metric.x);
            precise float opacity=LightStrength.w*radial*radial;
            precise float visibility=1.f-opacity;
            if(visibility<1.f)
            {
                FreshShadow[id.xy]=float4(visibility,hit.t,1.f,0.f);
                CurrentBlocker[id.xy]=float4(float2(hit.pixel),hit.depth,1.f);
                TraceDiagnostic[id.xy]=float4(float(step),float(refined),1.f,0.f);return;
            }
        }
        prev=now;
    }
}
