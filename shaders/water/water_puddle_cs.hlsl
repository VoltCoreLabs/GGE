// Original GGE, MIT. Explicit owned wet-land puddle SSR replacement of a
// known remaining diffuse proxy, following actual old G09 and G05 writers.
// No offscreen reflection, hidden light inference, or previous frame feedback.
#include "../ssr/ssr_common.hlsli"
cbuffer WaterPuddle : register(b0)
{
    float4 Projection;
    float4 Optics;
    float4 Absorption;
    float4 SunDirection;
    float4 SunRadiance;
    uint4 ExtentSteps;
    float4 TraceProjection;
    float4 TraceMetric;
    uint4 TraceExtentSteps;
};
Texture2D<float4> OldColor : register(t0);
Texture2D<float4> OldReflection : register(t1);
Texture2D<float4> OldTransmission : register(t2);
Texture2D<float4> OldDiagnostic : register(t3);
Texture2D<float4> Original : register(t4);
Texture2D<float> SurfaceDepth : register(t5);
Texture2D<float4> SurfaceNormal : register(t6);
Texture2D<float4> OwnedMaterial : register(t7);
Texture2D<float4> OwnedDiffuse : register(t8);
Texture2D<float> BackgroundDepth : register(t9);
Texture2D<float4> BackgroundNormal : register(t10);
Texture2D<float4> BackgroundColor : register(t11);
Texture2D<float4> OwnedDetailFoam : register(t12);
Texture2D<float4> FilmMaterial : register(t13);
Texture2D<float4> PuddleFilm : register(t14);
Texture2D<float4> FreshReflection : register(t15);
Texture2D<float4> CurrentHit : register(t16);
RWTexture2D<float4> WaterColor : register(u0);
RWTexture2D<float4> ReflectionHit : register(u1);
RWTexture2D<float4> TransmissionHit : register(u2);
RWTexture2D<float4> Diagnostic : register(u3);
static const float MinNormal=1.17549435e-38f;
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool rawTwo(float x){return asuint(x)==0x40000000u;}
bool positiveZeros(float4 x){return all(asuint(x)==0u);}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool rawFinite(float x){return (asuint(x)&0x7f800000u)!=0x7f800000u;}
bool rawBound(float x,float cap)
{
    uint b=asuint(x),mag=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||mag==0u)&&mag<=asuint(cap);
}
bool normalOrZeroBound(float x,float cap)
{
    uint mag=asuint(x)&0x7fffffffu;
    return rawBound(x,cap)&&(mag==0u||mag>=0x00800000u);
}
bool positiveBound(float x,float cap)
{
    uint b=asuint(x);
    return b>=0x00800000u&&b<=asuint(cap);
}
bool tiny(float x){return (asuint(x)&0x7fffffffu)<0x00800000u;}
bool rawColor(float4 c)
{
    return rawBound(c.x,64.f)&&rawBound(c.y,64.f)&&rawBound(c.z,64.f)&&rawBound(c.w,1.f);
}
bool depthQualified(float d){return rawBound(d,1.f)&&!rawOne(d);}
bool normalQualified(float4 n){return normalValid(n)&&rawOne(n.w);}
bool controlsValid()
{
    return validProjection(Projection)&&all(asuint(Projection)==asuint(TraceProjection))&&
      all(ExtentSteps==TraceExtentSteps)&&(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)&&ExtentSteps.w==5u&&
      positiveBound(Optics.w,1.f)&&normalOrZeroBound(Optics.z,1.f)&&
      rawFinite(Optics.x)&&Optics.x>=1.f&&Optics.x<=16.f&&rawFinite(Optics.y)&&Optics.y>=.025f&&Optics.y<=.5f&&
      normalOrZeroBound(Absorption.x,2.f)&&normalOrZeroBound(Absorption.y,2.f)&&normalOrZeroBound(Absorption.z,2.f)&&rawZero(Absorption.w)&&
      all(isfinite(SunDirection))&&all(abs(SunDirection.xyz)<=1.f)&&abs(orderedDot(SunDirection.xyz,SunDirection.xyz)-1.f)<=1e-4f&&rawZero(SunDirection.w)&&
      normalOrZeroBound(SunRadiance.x,16.f)&&normalOrZeroBound(SunRadiance.y,16.f)&&normalOrZeroBound(SunRadiance.z,16.f)&&rawZero(SunRadiance.w)&&
      rawFinite(TraceMetric.x)&&TraceMetric.x>=1.f&&TraceMetric.x<=12.f&&
      rawFinite(TraceMetric.y)&&TraceMetric.y>=.025f&&TraceMetric.y<=.5f&&positiveBound(TraceMetric.z,1.f)&&rawZero(TraceMetric.w);
}
uint composeLane(uint oldBits,uint originalBits,float diffuse,float reflected,float wetness,float weight)
{
    // Old cap or bitwise unchanged net wet color cannot prove a represented
    // change of the known diffuse proxy. No independent solar reconstruction.
    if(oldBits==asuint(64.f)||oldBits==originalBits||rawZero(diffuse)||tiny(weight))return oldBits;
    precise float base=asfloat(oldBits);
    precise float darkScale=.35f*wetness;
    if(tiny(darkScale))return oldBits;
    precise float darkening=darkScale*diffuse;
    if(tiny(darkening))return oldBits;
    precise float retained=diffuse*(1.f-darkScale);
    if(!positiveBound(retained,64.f)||asuint(retained)>(oldBits&0x7fffffffu))return oldBits;
    precise float residual=max(base-retained,0.f);
    if((oldBits&0x7fffffffu)>asuint(retained)&&tiny(residual))return oldBits;
    if(asuint(reflected)==asuint(retained))return oldBits;
    // Refuse the lane when a physically positive retained or reflected
    // weighted term can become subnormal or flush; keep any known residual.
    precise float keep=retained*(1.f-weight);
    precise float incoming=reflected*weight;
    if((!rawOne(weight)&&tiny(keep))||(!rawZero(reflected)&&tiny(incoming)))return oldBits;
    precise float difference=reflected-retained;
    precise float change=weight*difference;
    if(!rawFinite(change)||tiny(change))return oldBits;
    precise float other=residual+reflected;
    if(!rawFinite(other)||(!rawZero(other)&&tiny(other)))return oldBits;
    precise float candidate=min(64.f,max(min(base,other),min(max(base,other),base+change)));
    if(!rawFinite(candidate)||tiny(candidate)||
       (change>0.f&&candidate<=base)||(change<0.f&&candidate>=base))return oldBits;
    return asuint(candidate);
}
[numthreads(8,8,1)]
void CSWaterPuddle(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!validExtent(size)||any(id.xy>=size))return;
    uint w,h;
    OldColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldTransmission.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDiffuse.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDetailFoam.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FilmMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    PuddleFilm.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WaterColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReflectionHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    TransmissionHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 old=OldColor.Load(int3(id.xy,0)),rr=OldReflection.Load(int3(id.xy,0)),
      tr=OldTransmission.Load(int3(id.xy,0)),diag=OldDiagnostic.Load(int3(id.xy,0));
    uint4 raw=asuint(old);
    WaterColor[id.xy]=asfloat(raw);ReflectionHit[id.xy]=asfloat(asuint(rr));
    TransmissionHit[id.xy]=asfloat(asuint(tr));Diagnostic[id.xy]=asfloat(asuint(diag));
    if(!controlsValid()||!rawColor(old)||!rawTwo(diag.x)||!positiveBound(diag.y,1.f)||
        asuint(diag.z)!=0u||!rawOne(diag.w)||!positiveZeros(rr)||!positiveZeros(tr))return;
    float4 original=Original.Load(int3(id.xy,0));
    float d=SurfaceDepth.Load(int3(id.xy,0)),bd=BackgroundDepth.Load(int3(id.xy,0));
    float4 n=SurfaceNormal.Load(int3(id.xy,0)),m=OwnedMaterial.Load(int3(id.xy,0)),diffuse=OwnedDiffuse.Load(int3(id.xy,0));
    float4 fm=FilmMaterial.Load(int3(id.xy,0)),film=PuddleFilm.Load(int3(id.xy,0));
    if(!rawColor(original)||raw.w!=asuint(original.w)||!depthQualified(d)||asuint(d)!=asuint(bd)||
        !normalQualified(n)||any(asuint(n)!=asuint(BackgroundNormal.Load(int3(id.xy,0))))||
        any(asuint(original)!=asuint(BackgroundColor.Load(int3(id.xy,0))))||
        !rawTwo(m.x)||!positiveBound(m.y,1.f)||!rawBound(m.z,1.f)||m.z<.1f||!rawOne(m.w)||
        !zero4(OwnedDetailFoam.Load(int3(id.xy,0)))||
        !normalOrZeroBound(diffuse.x,64.f)||!normalOrZeroBound(diffuse.y,64.f)||!normalOrZeroBound(diffuse.z,64.f)||
        !rawZero(diffuse.w)||any((asuint(diffuse.rgb)&0x7fffffffu)>(asuint(original.rgb)&0x7fffffffu))||
        !positiveBound(film.x,1.f)||!positiveBound(film.y,.8f)||film.y<.02f||!rawZero(film.z)||!rawOne(film.w)||
        asuint(fm.x)!=asuint(film.y)||!positiveBound(fm.y,1.f)||!rawOne(fm.z)||!rawZero(fm.w))return;
    precise float wetness=Optics.w*m.y;
    if(asuint(wetness)!=asuint(diag.y))return;
    float4 reflected=FreshReflection.Load(int3(id.xy,0)),hit=CurrentHit.Load(int3(id.xy,0));
    if(!rawColor(reflected)||!positiveBound(reflected.w,1.f)||!hitValid(hit,size)||
        !rawBound(hit.x,float(size.x-1u))||!rawBound(hit.y,float(size.y-1u))||!positiveBound(hit.z,TraceProjection.y)||!rawOne(hit.w))return;
    uint2 target=uint2(hit.xy);
    if(any(asuint(hit.xy)!=asuint(float2(target)))||all(target==id.xy))return;
    float targetDepth=BackgroundDepth.Load(int3(target,0));float4 targetNormal=BackgroundNormal.Load(int3(target,0));
    float4 targetColor=BackgroundColor.Load(int3(target,0));
    if(!depthQualified(targetDepth)||!normalQualified(targetNormal)||!rawColor(targetColor)||
        asuint(hit.z)!=asuint(metricZ(targetDepth,TraceProjection))||any(asuint(reflected.rgb)!=asuint(targetColor.rgb)))return;
    precise float3 receiver=pointAt(id.xy,size,d,TraceProjection);
    precise float3 incident=receiver/sqrt(orderedDot(receiver,receiver));
    precise float facing=orderedDot(n.xyz,incident);
    if(!rawFinite(facing)||facing>=-.05f||facing<-1.0001f)return;
    precise float3 ray=incident-n.xyz*(2.f*facing);
    if(orderedDot(targetNormal.xyz,ray)>=-.05f)return;
    // Native G05 confidence already contains roughness^2 and trace strength;
    // independently compute only its ceiling, not another weight factor.
    precise float sharp=1.f-fm.x;
    precise float ceiling=sharp*sharp*TraceMetric.z;
    if(reflected.w>ceiling)return;
    precise float noV=min(-facing,1.f);
    precise float one=1.f-noV;
    precise float two=one*one;
    precise float fifth=two*two*one;
    const float eta=1.f/1.333f;
    const float f0=((1.f-eta)/(1.f+eta))*((1.f-eta)/(1.f+eta));
    precise float fresnel=f0+(1.f-f0)*fifth;
    precise float weight=film.x*wetness*fm.y*reflected.w*fresnel;
    if(!positiveBound(weight,1.f))return;
    WaterColor[id.xy]=asfloat(uint4(
        composeLane(raw.x,asuint(original.x),diffuse.x,reflected.x,wetness,weight),
        composeLane(raw.y,asuint(original.y),diffuse.y,reflected.y,wetness,weight),
        composeLane(raw.z,asuint(original.z),diffuse.z,reflected.z,wetness,weight),
        raw.w));
}
