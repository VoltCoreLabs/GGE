// Original GGE, MIT. Explicit current material optical F0, fixed-axis owned
// geometry and actual resolved on-screen hit. Final presentation only.
#include "ssr_common.hlsli"
cbuffer SsrFrame : register(b0)
{
    float4 Projection;
    float4 Metric;
    uint4 ExtentSteps;
};
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedMaterial : register(t1); // old roughness and independent blend cap
Texture2D<float4> ResolvedReflection : register(t2);
Texture2D<float> CurrentDepth : register(t3);
Texture2D<float4> CurrentNormal : register(t4);
Texture2D<float4> OpticalF0 : register(t5); // explicit linear RGB F0, raw valid1
Texture2D<float4> CurrentHit : register(t6);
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
[numthreads(8,8,1)]
void CSSsrFresnelComposite(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!validExtent(size)||any(id.xy>=size))return;
    uint w,h;LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OpticalF0.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 c=LinearBase.Load(int3(id.xy,0));
    if(!rawColor(c)){Composite[id.xy]=0.f;return;}
    Composite[id.xy]=c;
    if(!validProjection(Projection)||!all(isfinite(Metric))||Metric.x<1.f||Metric.x>12.f||
        Metric.y<.025f||Metric.y>.5f||Metric.z<MinPositiveNormal||Metric.z>1.f||Metric.w!=0.f||
        !(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)||ExtentSteps.w!=5u)return;
    float4 m=OwnedMaterial.Load(int3(id.xy,0)),r=ResolvedReflection.Load(int3(id.xy,0));
    float4 f=OpticalF0.Load(int3(id.xy,0)),h0=CurrentHit.Load(int3(id.xy,0));
    float d=CurrentDepth.Load(int3(id.xy,0));float4 n=CurrentNormal.Load(int3(id.xy,0));
    if(!rawMaterial(m)||m.x>=.9f||m.y<MinPositiveNormal||!rawColor(r)||r.w<MinPositiveNormal||
        !rawOptical(f)||!rawDepth(d)||!normalValid(n)||!hitValid(h0,size))return;
    uint2 target=uint2(h0.xy);
    if(all(target==id.xy)||any(asuint(h0.xy)!=asuint(float2(target)))||!rawBound(h0.z,Projection.y))return;
    float hd=CurrentDepth.Load(int3(target,0));float4 hn=CurrentNormal.Load(int3(target,0));
    if(!rawDepth(hd)||!normalValid(hn)||asuint(h0.z)!=asuint(metricZ(hd,Projection))||
        !rawColor(LinearBase.Load(int3(target,0))))return;
    precise float3 pos=pointAt(id.xy,size,d,Projection);
    precise float3 incident=pos/sqrt(orderedDot(pos,pos));
    precise float facing=orderedDot(n.xyz,incident);
    if(!isfinite(facing)||facing>=-.05f||facing<-1.0001f)return;
    precise float3 reflected=incident-n.xyz*(2.f*facing);
    if(orderedDot(hn.xyz,reflected)>=-.05f)return;
    // The tiny upper numerical tolerance is only for a valid normalized
    // normal/ray pair; never turn malformed backfaces into a positive angle.
    float noV=min(-facing,1.f);
    precise float one=1.f-noV;
    precise float two=one*one;
    precise float five=two*two*one;
    float3 fresnel=f.rgb+(1.f-f.rgb)*five;
    float3 weight=(m.y*r.w)*saturate(fresnel);
    uint4 result=asuint(c);
    [unroll] for(uint k=0u;k<3u;++k)
    {
        if(weight[k]>=MinPositiveNormal&&asuint(c[k])!=asuint(r[k]))
            result[k]=asuint(clamp(lerp(c[k],r[k],weight[k]),min(c[k],r[k]),max(c[k],r[k])));
    }
    Composite[id.xy]=asfloat(result);
}
