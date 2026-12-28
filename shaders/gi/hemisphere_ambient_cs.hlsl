// Original GGE, MIT. Explicit owned two-uniform-hemisphere Lambert ambient
// replacement. No inferred environment, sky visibility or AO attenuation.
#include "diffuse_common.hlsli"
cbuffer HemisphereAmbient : register(b0)
{
    float4 Projection;
    float4 UpperRadiance;
    float4 LowerRadiance;
    float4 StrengthReserved;
    uint4 ExtentReserved;
};
Texture2D<float4> Original : register(t0);
Texture2D<float> DeviceDepth : register(t1);
Texture2D<float4> WorldNormal : register(t2);
Texture2D<float4> OwnedAlbedo : register(t3);
Texture2D<float4> OwnedPriorAmbient : register(t4);
Texture2D<float4> OwnedHemisphereVisibility : register(t5);
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> TargetAmbient : register(u1);
RWTexture2D<float4> Diagnostic : register(u2); // upper cosine weight, upper/lower visibility, valid
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool normalOrZeroBound(float x,float upper)
{
    uint b=asuint(x),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&(m==0u||m>=0x00800000u)&&m<=asuint(upper);
}
bool validRgb(float3 rgb,float upper)
{
    return normalOrZeroBound(rgb.x,upper)&&normalOrZeroBound(rgb.y,upper)&&normalOrZeroBound(rgb.z,upper);
}
bool controlsValid()
{
    return projectionValid(Projection)&&validRgb(UpperRadiance.rgb,16.f)&&rawZero(UpperRadiance.w)&&
      validRgb(LowerRadiance.rgb,16.f)&&rawZero(LowerRadiance.w)&&
      normalOrZeroBound(StrengthReserved.x,1.f)&&!rawZero(StrengthReserved.x)&&
      rawZero(StrengthReserved.y)&&rawZero(StrengthReserved.z)&&rawZero(StrengthReserved.w)&&all(ExtentReserved.zw==0u);
}
uint correctedLane(uint original,float prior,float target)
{
    // Do not execute plus/minus zero on the original raw payload, including
    // valid signed zero or positive subnormal source bits.
    precise float difference=target-prior;
    precise float change=StrengthReserved.x*difference;
    if(!isfinite(change)||abs(change)<MinPositiveNormal)return original;
    return asuint(clamp(asfloat(original)+change,0.f,64.f));
}
[numthreads(8,8,1)]
void CSHemisphereAmbient(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentReserved.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedPriorAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedHemisphereVisibility.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    TargetAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 base=Original.Load(int3(id.xy,0));uint4 raw=asuint(base);
    Composite[id.xy]=baseValid(base)?asfloat(raw):0.f;TargetAmbient[id.xy]=0.f;Diagnostic[id.xy]=0.f;
    if(!baseValid(base)||!controlsValid())return;
    float d=DeviceDepth.Load(int3(id.xy,0));
    float4 n=WorldNormal.Load(int3(id.xy,0)),albedo=OwnedAlbedo.Load(int3(id.xy,0));
    float4 prior=OwnedPriorAmbient.Load(int3(id.xy,0)),access=OwnedHemisphereVisibility.Load(int3(id.xy,0));
    if(!depthValid(d)||!normalValid(n)||!rawOne(n.w)||
       !validRgb(albedo.rgb,1.f)||!rawOne(albedo.w)||
       !validRgb(prior.rgb,64.f)||!rawZero(prior.w)||
       any((asuint(prior.rgb)&0x7fffffffu)>(raw.rgb&0x7fffffffu))||
       !normalOrZeroBound(access.x,1.f)||!normalOrZeroBound(access.y,1.f)||
       !rawZero(access.z)||!rawOne(access.w))return;
    float z=metricZ(d,Projection);
    if(!isfinite(z)||z<Projection.x||z>=Projection.y)return;
    precise float3 pos=atZ(id.xy,size,z,Projection);
    precise float3 incident=pos/sqrt(orderedDot(pos,pos));
    if(!all(isfinite(incident))||orderedDot(n.xyz,incident)>=-.05f)return;
    // Exact cosine-convolved upper/lower constant incident radiance under
    // the Lambert model (1/pi cancels the projected hemisphere integral).
    // Visibility is an explicit current normal-specific irradiance factor,
    // never inferred from this depth/normal or an existing AO signal.
    precise float upper=saturate(.5f*(1.f+n.y));
    precise float lower=1.f-upper;
    precise float3 target=albedo.rgb*((upper*access.x)*UpperRadiance.rgb+(lower*access.y)*LowerRadiance.rgb);
    if(!all(isfinite(target)))return;
    target=clamp(target,0.f,16.f);
    Composite[id.xy]=asfloat(uint4(
        correctedLane(raw.x,prior.x,target.x),
        correctedLane(raw.y,prior.y,target.y),
        correctedLane(raw.z,prior.z,target.z),
        raw.w));
    TargetAmbient[id.xy]=float4(target,0.f);
    Diagnostic[id.xy]=float4(upper,access.xy,1.f);
}
