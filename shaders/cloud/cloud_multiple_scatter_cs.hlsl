// Original GGE, MIT. Bounded current-only isotropic cloud redistribution proxy.
// No density sampling, inferred light, physical multiple-transport or game claim.
cbuffer CloudReference : register(b0)
{
    float4 OriginTime;       // xyz world-space camera (metres), w scripted seconds
    float4 BoxMinExtinction; // xyz world-space lower bound, w max extinction (m^-1)
    float4 BoxMaxVariation;  // xyz upper bound, w homogeneous-to-patterned mix
    float4 WindScale;        // xz world-space m/s, y reserved zero, w noise cells per metre
    float4 SunDirectionG;    // xyz unit to-sun, w Henyey-Greenstein anisotropy
    float4 SunRadiance;      // linear RGB incident radiance, reserved w=0
    float4 Ambient;          // linear RGB isotropic effective source radiance, reserved w=0
    uint4 ExtentStepsSeed;   // xy non-MSAA texel dimensions, z [1,64], w lattice seed
    float4 WeatherShape;    // coverage, extinction gain, edge feather, vertical taper
    uint4 LightSteps;       // 2 or 4 secondary midpoint samples; reserved zero
    float4 MultipleScatterControl; // explicit redistribution fraction, reserved zero
};
Texture2D<float4> Background : register(t0);
Texture2D<float4> RayDepth : register(t1);
Texture2D<float4> OldComposite : register(t2);
Texture2D<float4> OldScatterT : register(t3);
Texture2D<float4> OldGeometry : register(t4);
Texture2D<float4> SingleComposite : register(t5);
Texture2D<float4> SingleScatterT : register(t6);
Texture2D<float4> SelfShadowDiagnostic : register(t7);
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> ScatterT : register(u1);

static const float MaxDistance=100000.f;
static const float MinNormal=1.17549435e-38f;
bool unitVector(float3 v)
{
    if (!all(isfinite(v)) || any(abs(v) > 1.0f)) return false;
    // Match the Rust binary32 gate: separate products, left-associated adds and subtraction.
    // Precise prevents FXC from contracting into MAD/dot or reassociating the boundary check.
    precise float error = ((v.x * v.x + v.y * v.y) + v.z * v.z) - 1.0f;
    return abs(error) <= 1e-4f;
}

bool validSettings()
{
    return all(isfinite(OriginTime)) && all(abs(OriginTime.xyz) <= MaxDistance) &&
           OriginTime.w >= 0.0 && OriginTime.w <= 10000.0 &&
           all(isfinite(BoxMinExtinction)) && all(isfinite(BoxMaxVariation)) &&
           all(abs(BoxMinExtinction.xyz) <= MaxDistance) && all(abs(BoxMaxVariation.xyz) <= MaxDistance) &&
           all(BoxMaxVariation.xyz - BoxMinExtinction.xyz >= 0.01) &&
           BoxMinExtinction.w >= 0.0 && BoxMinExtinction.w <= 1.0 &&
           BoxMaxVariation.w >= 0.0 && BoxMaxVariation.w <= 1.0 &&
           all(isfinite(WindScale)) && all(abs(WindScale.xz) <= 100.0) &&
           WindScale.y == 0.0 && WindScale.w >= 0.00001 && WindScale.w <= 1.0 &&
           unitVector(SunDirectionG.xyz) && isfinite(SunDirectionG.w) && abs(SunDirectionG.w) <= 0.8 &&
           all(isfinite(SunRadiance)) && all(SunRadiance.xyz >= 0.0) &&
           all(SunRadiance.xyz <= 1000.0) && SunRadiance.w == 0.0 &&
           all(isfinite(Ambient)) && all(Ambient.xyz >= 0.0) && all(Ambient.xyz <= 1000.0) &&
           Ambient.w == 0.0 &&
           all(ExtentStepsSeed.xy >= 1u) && all(ExtentStepsSeed.xy <= 4096u) &&
           ExtentStepsSeed.z >= 1u && ExtentStepsSeed.z <= 64u;
}
bool validWeather()
{
    return all(isfinite(WeatherShape)) &&
           all(WeatherShape.xy >= 0.0f) && all(WeatherShape.xy <= 1.0f) &&
           WeatherShape.z >= 0.125f && WeatherShape.z <= 0.1875f &&
           WeatherShape.w >= 0.09375f && WeatherShape.w <= 0.25f;
}
bool rawNonnegative(float v)
{
    uint b=asuint(v),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&m<0x7f800000u;
}
bool rawBound(float v,float maxValue)
{
    return rawNonnegative(v)&&(asuint(v)&0x7fffffffu)<=asuint(maxValue);
}
bool normalOrZeroBound(float v,float maxValue)
{
    uint mag=asuint(v)&0x7fffffffu;
    return rawBound(v,maxValue)&&(mag==0u||mag>=0x00800000u);
}
bool rawRgb(float3 v)
{
    return rawNonnegative(v.x)&&rawNonnegative(v.y)&&rawNonnegative(v.z);
}
bool rawSource(float4 v)
{
    return rawBound(v.x,10000.f)&&rawBound(v.y,10000.f)&&rawBound(v.z,10000.f)&&rawBound(v.w,1.f);
}
bool orderedPair(float3 first,float3 second)
{
    // Bit magnitudes are ordered for finite nonnegative IEEE-754, including
    // subnormals and both signs of zero; no DAZ-only negative admission.
    return rawRgb(first)&&rawRgb(second)&&all((asuint(first)&0x7fffffffu)>=(asuint(second)&0x7fffffffu));
}
uint2 correctedLane(float firstS,float firstC,uint rawS,uint rawC,float sun,float factor)
{
    uint2 original=uint2(rawS,rawC);
    if((asuint(sun)&0x7fffffffu)==0u||factor<=0.f)return original;
    float singleS=asfloat(rawS),singleC=asfloat(rawC);
    // Candidate nonnegative, bounded by the actual old single-shadow loss
    // headroom; an invalid ordered pair is refused before reaching this lane.
    precise float candidate=factor*sun;
    precise float room=firstS-singleS;
    if(!isfinite(candidate)||candidate<=0.f||room<=0.f)return original;
    precise float adjusted=singleS+min(candidate,room);
    if(!isfinite(adjusted))return original;
    float nextS=min(firstS,adjusted);
    precise float delta=nextS-singleS;
    if(!isfinite(delta)||delta<=0.f)return original;
    precise float corrected=singleC+delta;
    if(!isfinite(corrected))return original;
    float nextC=min(firstC,corrected);
    return uint2(asuint(nextS),nextC>singleC?asuint(nextC):rawC);
}
[numthreads(8,8,1)]
void CSCloudMultipleScatter(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentStepsSeed.xy;
    if(any(size==0u)||any(size>4096u)||size.x*size.y>262144u||any(id.xy>=size))return;
    uint w,h;
    Background.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    RayDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldComposite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldScatterT.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldGeometry.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SingleComposite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SingleScatterT.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SelfShadowDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ScatterT.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 source=Background.Load(int3(id.xy,0)),ray=RayDepth.Load(int3(id.xy,0));
    float4 oldC=OldComposite.Load(int3(id.xy,0)),oldS=OldScatterT.Load(int3(id.xy,0));
    float4 geo=OldGeometry.Load(int3(id.xy,0));
    float4 singleC=SingleComposite.Load(int3(id.xy,0)),singleS=SingleScatterT.Load(int3(id.xy,0));
    float4 diag=SelfShadowDiagnostic.Load(int3(id.xy,0));
    // The actual current second native writer is the raw fallback. Its
    // finite malformed-source diagnostic is never converted into valid color.
    Composite[id.xy]=singleC;
    ScatterT[id.xy]=singleS;
    if(!rawSource(source)||!unitVector(ray.xyz)||!rawBound(ray.w,MaxDistance)||
        !rawBound(geo.x,MaxDistance)||!rawBound(geo.y,MaxDistance)||!rawBound(geo.z,MaxDistance)||
        asuint(geo.w)!=asuint(ray.w)||geo.z<=geo.y||geo.z>ray.w||
        ((asuint(geo.x)&0x7fffffffu)!=0u&&(geo.x<geo.y||geo.x>geo.z))||
        !orderedPair(oldC.rgb,singleC.rgb)||!orderedPair(oldS.rgb,singleS.rgb)||
        asuint(oldC.w)!=asuint(source.w)||asuint(singleC.w)!=asuint(source.w)||
        !rawBound(oldS.w,1.f)||asuint(oldS.w)!=asuint(singleS.w))return;
    if(!validSettings()||!validWeather()||!normalOrZeroBound(MultipleScatterControl.x,.5f)||MultipleScatterControl.x<MinNormal||
       any((asuint(MultipleScatterControl.yzw)&0x7fffffffu)!=0u)||
       !rawBound(SunRadiance.x,1000.f)||!rawBound(SunRadiance.y,1000.f)||!rawBound(SunRadiance.z,1000.f)||
       (asuint(SunRadiance.w)&0x7fffffffu)!=0u||
       ExtentStepsSeed.z<1u||ExtentStepsSeed.z>64u||
       (LightSteps.x!=2u&&LightSteps.x!=4u)||any(LightSteps.yzw!=0u))return;
    if(asuint(diag.x)!=asuint(float(ExtentStepsSeed.z))||
       !rawBound(diag.y,float(ExtentStepsSeed.z*LightSteps.x))||diag.y<=0.f||
       !rawBound(diag.z,1.f)||!rawBound(diag.w,1.f)||
       (asuint(diag.z)&0x7fffffffu)==0u||
       (asuint(diag.z)&0x7fffffffu)>(asuint(diag.w)&0x7fffffffu))return;
    uint secondary=uint(diag.y);
    if(asuint(diag.y)!=asuint(float(secondary))||secondary%LightSteps.x!=0u)return;
    // Dimensionless actual lost direct weight and separately integrated
    // opacity, never reconstructed from T; isotropic 1/(4 pi) heuristic.
    precise float factor=((diag.z*diag.w)*MultipleScatterControl.x)/12.566370614359172f;
    uint4 rawS=asuint(singleS),rawC=asuint(singleC);
    uint2 x=correctedLane(oldS.x,oldC.x,rawS.x,rawC.x,SunRadiance.x,factor);
    uint2 y=correctedLane(oldS.y,oldC.y,rawS.y,rawC.y,SunRadiance.y,factor);
    uint2 z=correctedLane(oldS.z,oldC.z,rawS.z,rawC.z,SunRadiance.z,factor);
    ScatterT[id.xy]=asfloat(uint4(x.x,y.x,z.x,rawS.w));
    Composite[id.xy]=asfloat(uint4(x.y,y.y,z.y,rawC.w));
}
