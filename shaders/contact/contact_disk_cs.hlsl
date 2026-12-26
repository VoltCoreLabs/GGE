// Original GGE, MIT. Four equally weighted rays of an explicitly owned finite
// angular light disk. Unconfirmed/offscreen rays are LIT, never reweighted.
#include "contact_common.hlsli"
cbuffer ContactDiskFrame : register(b0)
{
    float4 Projection;
    float4 LightStrength;
    float4 Metric; // same bounded metric reach/thickness, raw reserved zero
    uint4 ExtentSteps; // width, height, exact 16 coarse / 4 refine per ray
    float4 TangentRadius; // explicit unit tangent + tangent of angular radius
};
Texture2D<float> DeviceDepth : register(t0);
Texture2D<float4> WorldNormal : register(t1);
Texture2D<float4> ReceiverCasterMask : register(t2);
Texture2D<float4> OwnedDirect : register(t3);
Texture2D<float4> LinearBase : register(t4);
RWTexture2D<float4> DiskShadow : register(u0);
RWTexture2D<float4> DiskDiagnostic : register(u1); // actual coarse, refinement, effective blockers, attempted rays

struct RaySample{uint2 pixel;float depth;float delta;float4 n;float4 mask;float t;};
bool sampleDiskRay(float3 origin,float3 direction,float t,out RaySample s)
{
    s.pixel=0u;s.depth=0.f;s.delta=0.f;s.n=0.f;s.mask=0.f;s.t=t;
    precise float3 q=origin+direction*t;float2 uv;
    if(!projectPoint(q,Projection,uv))return false;
    precise float2 texel=uv*float2(ExtentSteps.xy);s.pixel=uint2(texel);
    if(any(s.pixel>=ExtentSteps.xy))return false;
    float d=DeviceDepth.Load(int3(s.pixel,0));if(!depthValid(d))return false;
    s.depth=metricZ(d,Projection);precise float diff=q.z-s.depth;s.delta=diff;
    s.n=WorldNormal.Load(int3(s.pixel,0));s.mask=ReceiverCasterMask.Load(int3(s.pixel,0));
    return (asuint(s.depth)&0x7f800000u)!=0x7f800000u&&(asuint(s.delta)&0x7f800000u)!=0x7f800000u;
}
bool candidate(RaySample s,uint2 receiver)
{
    return any(s.pixel!=receiver)&&maskValid(s.mask)&&s.mask.y==1.f&&normalValid(s.n);
}
bool sameCaster(RaySample a,RaySample b)
{
    return maskValid(a.mask)&&maskValid(b.mask)&&all(a.mask==b.mask)&&a.mask.y==1.f
       &&normalValid(a.n)&&normalValid(b.n)&&orderedDot(a.n.xyz,b.n.xyz)>=.95f
       &&abs(a.depth-b.depth)<=max(.025f,abs(a.depth)*.01f)&&all(abs(int2(a.pixel)-int2(b.pixel))<=1);
}
bool traceDiskRay(uint2 receiver,float3 origin,float3 direction,inout uint coarse,inout uint refined,
                  out float opacity,out float distance)
{
    opacity=0.f;distance=0.f;
    RaySample prev;if(!sampleDiskRay(origin,direction,0.f,prev))return false;
    bool didRefine=false;
    [loop] for(uint step=1u;step<=16u;++step)
    {
        precise float t=float(step)*Metric.x/16.f;coarse++;
        RaySample now;if(!sampleDiskRay(origin,direction,t,now))return false;
        if(any(now.pixel!=receiver)&&now.delta>=0.f&&(!maskValid(now.mask)||!normalValid(now.n)))return false;
        RaySample hit=now;
        bool zeroCross=(prev.delta<0.f)!=(now.delta<0.f);
        bool bandCross=prev.delta>Metric.y&&now.delta>=0.f&&now.delta<=Metric.y;
        if(!didRefine&&candidate(prev,receiver)&&candidate(now,receiver)&&sameCaster(prev,now)&&(zeroCross||bandCross))
        {
            // At most one four-bisection crossing refinement per actual ray.
            didRefine=true;
            float threshold=zeroCross?0.f:Metric.y;RaySample a=prev,b=now;
            [unroll] for(uint r=0u;r<4u;++r)
            {
                refined++;
                precise float midT=(a.t+b.t)*.5f;RaySample mid;
                if(!sampleDiskRay(origin,direction,midT,mid)||!candidate(mid,receiver)||!sameCaster(prev,mid))return false;
                if((mid.delta<threshold)==(a.delta<threshold))a=mid;else b=mid;
            }
            if(zeroCross){if(a.delta>=0.f)hit=a;else hit=b;}
            else if(a.delta<=Metric.y)hit=a;else hit=b;
        }
        if(candidate(hit,receiver)&&hit.t>=.08f&&hit.delta>=0.f&&hit.delta<=Metric.y)
        {
            precise float radial=saturate(1.f-hit.t/Metric.x);
            precise float dark=LightStrength.w*radial*radial;
            precise float visibility=1.f-dark;
            if(visibility<1.f){opacity=dark;distance=hit.t;return true;}
        }
        prev=now;
    }
    return false;
}
bool controlsValid()
{
    return projectionValid(Projection)&&all((asuint(LightStrength)&0x7f800000u)!=0x7f800000u)
        &&all(abs(LightStrength.xyz)<=1.f)&&abs(orderedDot(LightStrength.xyz,LightStrength.xyz)-1.f)<=1e-4f
        &&rawNN1(LightStrength.w)&&LightStrength.w>=MinPositiveNormal&&LightStrength.w<=1.f
        &&all((asuint(Metric)&0x7f800000u)!=0x7f800000u)&&Metric.x>=.25f&&Metric.x<=3.f
        &&Metric.y>=.015f&&Metric.y<=.25f&&rawZero(Metric.z)&&rawZero(Metric.w)
        &&ExtentSteps.z==16u&&ExtentSteps.w==4u
        &&all((asuint(TangentRadius)&0x7f800000u)!=0x7f800000u)&&all(abs(TangentRadius.xyz)<=1.f)
        &&abs(orderedDot(TangentRadius.xyz,TangentRadius.xyz)-1.f)<=1e-4f
        &&abs(orderedDot(LightStrength.xyz,TangentRadius.xyz))<=1e-4f
        &&TangentRadius.w>=.000244140625f&&TangentRadius.w<=.125f;
}
float3 unitVector(float3 v)
{
    precise float l2=orderedDot(v,v);
    precise float3 result=v/sqrt(l2);return result;
}
[numthreads(8,8,1)]
void CSContactDisk(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReceiverCasterMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DiskShadow.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DiskDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DiskShadow[id.xy]=float4(1,0,0,0);DiskDiagnostic[id.xy]=0.f;
    if(!controlsValid())return;
    float d=DeviceDepth.Load(int3(id.xy,0));float4 n=WorldNormal.Load(int3(id.xy,0)),m=ReceiverCasterMask.Load(int3(id.xy,0));
    float4 light=OwnedDirect.Load(int3(id.xy,0)),base=LinearBase.Load(int3(id.xy,0));
    if(!depthValid(d)||!normalValid(n)||!maskValid(m)||m.x!=1.f||!directValid(base,light)||!any(light.rgb>=MinPositiveNormal))return;
    precise float3 center=reconstruct(id.xy,size,d,Projection);
    if(orderedDot(n.xyz,center)>=-.001f||orderedDot(n.xyz,LightStrength.xyz)<=.01f)return;
    precise float3 origin=center+n.xyz*.04f;
    // Explicit oriented disk. Four equal samples at radius r/sqrt(2),
    // matching the disk's second moment; no random time-varying rotation.
    precise float3 bitangent=unitVector(cross(LightStrength.xyz,TangentRadius.xyz));
    precise float r=TangentRadius.w*.70710678f;
    uint coarse=0u,refined=0u,accepted=0u,attempted=0u;float sum=0.f,minDistance=Metric.x;
    [unroll] for(uint k=0u;k<4u;++k)
    {
        float3 axis=k<2u?TangentRadius.xyz:bitangent;
        precise float3 direction=unitVector(LightStrength.xyz+axis*((k&1u)==0u?r:-r));
        if(orderedDot(n.xyz,direction)<=.01f)continue;
        attempted++;
        float opacity,distance;
        if(traceDiskRay(id.xy,origin,direction,coarse,refined,opacity,distance))
        {
            accepted++;sum+=opacity;minDistance=min(minDistance,distance);
        }
    }
    DiskDiagnostic[id.xy]=float4(float(coarse),float(refined),float(accepted),float(attempted));
    precise float visibility=1.f-.25f*sum; // fixed four, even for missing rays
    if(accepted>0u&&visibility<1.f)DiskShadow[id.xy]=float4(visibility,minDistance,1.f,0.f);
}
