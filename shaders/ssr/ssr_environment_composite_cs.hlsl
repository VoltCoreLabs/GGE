// Original GGE, MIT. Explicit current six-axis radiance fallback only.
// This pass cannot supply temporal history or infer an environment from RGB.
#include "ssr_common.hlsli"
cbuffer SsrFrame : register(b0)
{
    float4 Projection;
    float4 Metric;
    uint4 ExtentSteps;
    float4 PositiveX;
    float4 NegativeX;
    float4 PositiveY;
    float4 NegativeY;
    float4 PositiveZ;
    float4 NegativeZ;
    float4 EnvironmentControl; // independently authored strength, reserved zero
};
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedMaterial : register(t1); // old roughness and independent blend cap
Texture2D<float4> ResolvedReflection : register(t2);
Texture2D<float> CurrentDepth : register(t3);
Texture2D<float4> CurrentNormal : register(t4);
Texture2D<float4> OpticalF0 : register(t5); // explicit linear RGB F0, raw valid1
Texture2D<float4> CurrentHit : register(t6);
Texture2D<float4> FresnelReference : register(t7); // actual old current native output
RWTexture2D<float4> Composite : register(u0);

static const float MinPositiveNormal=1.17549435e-38f;

bool rawBound(float v,float upper)
{
    uint b=asuint(v),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&m<=asuint(upper);
}
bool normalOrZeroBound(float v,float upper)
{
    uint b=asuint(v)&0x7fffffffu;
    return rawBound(v,upper)&&(b==0u||b>=0x00800000u);
}
bool rawColor(float4 c)
{
    return rawBound(c.x,64.f)&&rawBound(c.y,64.f)&&rawBound(c.z,64.f)&&rawBound(c.w,1.f);
}
bool rawMaterial(float4 m)
{
    return rawBound(m.x,1.f)&&normalOrZeroBound(m.y,1.f)&&asuint(m.z)==asuint(1.f)&&
        (asuint(m.w)&0x7fffffffu)==0u;
}
bool rawOptical(float4 f)
{
    return normalOrZeroBound(f.x,1.f)&&normalOrZeroBound(f.y,1.f)&&normalOrZeroBound(f.z,1.f)&&
        asuint(f.w)==asuint(1.f)&&any((asuint(f.rgb)&0x7fffffffu)!=0u);
}
bool rawDepth(float d){return rawBound(d,1.f)&&(asuint(d)&0x7fffffffu)<asuint(1.f);}

bool rawAxis(float4 a)
{
    return normalOrZeroBound(a.x,64.f)&&normalOrZeroBound(a.y,64.f)&&normalOrZeroBound(a.z,64.f)&&
        (asuint(a.w)&0x7fffffffu)==0u;
}
uint correctedLane(uint prior,float base,float screen,float env,float weight)
{
    if(weight<MinPositiveNormal||asuint(base)==asuint(env))return prior;
    float old=asfloat(prior);
    precise float delta=(env-base)*weight;
    precise float next=old+delta;
    if(!isfinite(next))return prior;
    float lo=min(old,min(base,min(screen,env))),hi=max(old,max(base,max(screen,env)));
    float result=clamp(next,max(0.f,lo),min(64.f,hi));
    return result==old?prior:asuint(result);
}
[numthreads(8,8,1)]
void CSSsrEnvironmentComposite(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!validExtent(size)||any(id.xy>=size))return;
    uint w,h;LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OpticalF0.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FresnelReference.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 c=LinearBase.Load(int3(id.xy,0)),old=FresnelReference.Load(int3(id.xy,0));
    // Exact current native reference is authoritative, including its
    // malformed-source finite diagnostic and all unmodified raw channels.
    Composite[id.xy]=old;
    if(!rawColor(c)||!rawColor(old)||asuint(old.w)!=asuint(c.w)||
       !validProjection(Projection)||!all(isfinite(Metric))||Metric.x<1.f||Metric.x>12.f||
       Metric.y<.025f||Metric.y>.5f||Metric.z<MinPositiveNormal||Metric.z>1.f||Metric.w!=0.f||
       !(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)||ExtentSteps.w!=5u||
       !normalOrZeroBound(EnvironmentControl.x,1.f)||EnvironmentControl.x<MinPositiveNormal||
       any((asuint(EnvironmentControl.yzw)&0x7fffffffu)!=0u)||
       !rawAxis(PositiveX)||!rawAxis(NegativeX)||!rawAxis(PositiveY)||!rawAxis(NegativeY)||
       !rawAxis(PositiveZ)||!rawAxis(NegativeZ))return;
    float4 m=OwnedMaterial.Load(int3(id.xy,0)),r=ResolvedReflection.Load(int3(id.xy,0));
    float4 f=OpticalF0.Load(int3(id.xy,0)),h0=CurrentHit.Load(int3(id.xy,0));
    float d=CurrentDepth.Load(int3(id.xy,0));float4 n=CurrentNormal.Load(int3(id.xy,0));
    if(!rawMaterial(m)||m.x>=.9f||m.y<MinPositiveNormal||!rawOptical(f)||
       !rawDepth(d)||!normalValid(n))return;
    precise float3 pos=pointAt(id.xy,size,d,Projection);
    precise float3 incident=pos/sqrt(orderedDot(pos,pos));
    precise float facing=orderedDot(n.xyz,incident);
    if(!isfinite(facing)||facing>=-.05f||facing<-1.0001f)return;
    precise float3 reflected=incident-n.xyz*(2.f*facing);
    // Canonical simultaneous raw +0 tuples mean no supported current SSR
    // estimate. They do not prove why the old trace terminated.
    bool miss=all(asuint(r)==0u)&&all(asuint(h0)==0u);
    float confidence=0.f;
    float3 screen=c.rgb;
    if(!miss)
    {
        if(!rawColor(r)||r.w<MinPositiveNormal||!hitValid(h0,size))return;
        uint2 target=uint2(h0.xy);
        if(all(target==id.xy)||any(asuint(h0.xy)!=asuint(float2(target)))||!rawBound(h0.z,Projection.y))return;
        float hd=CurrentDepth.Load(int3(target,0));float4 hn=CurrentNormal.Load(int3(target,0));
        if(!rawDepth(hd)||!normalValid(hn)||asuint(h0.z)!=asuint(metricZ(hd,Projection))||
           !rawColor(LinearBase.Load(int3(target,0)))||orderedDot(hn.xyz,reflected)>=-.05f)return;
        confidence=r.w;
        screen=r.rgb;
    }
    else if(any(asuint(old)!=asuint(c)))return;
    precise float sharp=1.f-m.x;
    precise float ceiling=sharp*sharp*Metric.z;
    // Actual old confidence (including edge fade) is the already-used
    // portion of the old trace strength and roughness budget.
    if(confidence>=ceiling)return;
    precise float headroom=(ceiling-confidence)*EnvironmentControl.x;
    if(headroom<MinPositiveNormal)return;
    precise float3 r2=reflected*reflected;
    precise float sum=(r2.x+r2.y)+r2.z;
    if(!isfinite(sum)||sum<.99f||sum>1.01f)return;
    precise float3 axisWeights=r2/sum;
    float3 cx=reflected.x>=0.f?PositiveX.rgb:NegativeX.rgb;
    float3 cy=reflected.y>=0.f?PositiveY.rgb:NegativeY.rgb;
    float3 cz=reflected.z>=0.f?PositiveZ.rgb:NegativeZ.rgb;
    precise float3 directional=(cx*axisWeights.x+cy*axisWeights.y)+cz*axisWeights.z;
    precise float3 mean=((PositiveX.rgb+NegativeX.rgb)+(PositiveY.rgb+NegativeY.rgb))+
        (PositiveZ.rgb+NegativeZ.rgb);
    mean*=1.f/6.f;
    precise float roughMix=m.x*m.x;
    float3 env=clamp(lerp(directional,mean,roughMix),0.f,64.f);
    float noV=min(-facing,1.f);
    precise float one=1.f-noV;
    precise float two=one*one;
    precise float five=two*two*one;
    float3 fresnel=f.rgb+(1.f-f.rgb)*five;
    float3 weight=(m.y*headroom)*saturate(fresnel);
    uint4 raw=asuint(old);
    Composite[id.xy]=asfloat(uint4(
        correctedLane(raw.x,c.x,screen.x,env.x,weight.x),
        correctedLane(raw.y,c.y,screen.y,env.y,weight.y),
        correctedLane(raw.z,c.z,screen.z,env.z,weight.z),raw.w));
}
