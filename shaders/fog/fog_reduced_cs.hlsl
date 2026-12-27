// Original GGE, MIT. Conservative current owned fog; no temporal or game source.
// The old full shader's fixed six inputs, outputs and 128-byte ABI stay intact.
#include "fog_volume_cs.hlsl"

// Seed uses u0 as half optical and u1 as half key. Resolve uses the original
// full u0..u2 outputs and the two private, current half textures below.
Texture2D<float4> ReducedOptical : register(t6);
Texture2D<float4> ReducedKey : register(t7);

bool sourceSize(uint2 size)
{
    uint w,h;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    Background.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    BackDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    FrontLayer.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    FrontDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    SurfaceMask.GetDimensions(w,h);return all(uint2(w,h)==size);
}

// No quantization of depth. Splitting its raw bits into two numeric 16-bit
// float lanes keeps even a subnormal depth's key exact through typed storage.
float4 tileKey(uint2 key)
{
    return float4(float(key.x&65535u),float(key.x>>16u),float(key.y),float(ExtentSteps.z));
}
bool coherentPixel(uint2 p,out uint2 key,out float4 original)
{
    key=0u;
    original=Original.Load(int3(p,0));
    float4 mask=SurfaceMask.Load(int3(p,0));
    if(!baseValid(original)||!maskValid(mask)||!rawZero(mask.y))return false;
    float4 background=Background.Load(int3(p,0)),front=FrontLayer.Load(int3(p,0));
    if(!composeKnown(original,background,front,false))return false;
    float back=BackDepth.Load(int3(p,0)),depthFront=FrontDepth.Load(int3(p,0));
    bool sky=rawTwo(mask.x);
    if((sky&&!rawOne(back))||(!sky&&!depthValid(back))||!rawOne(depthFront))return false;
    key=uint2(asuint(back),sky?2u:1u);
    return true;
}
float3 sourceRay(uint2 p,uint2 size)
{
    precise float2 uv=(float2(p)+.5f)/float2(size);
    precise float x=(uv.x*2.f-1.f)*Projection.z;
    precise float y=(uv.y*(-2.f)+1.f)*Projection.w;
    precise float xy=x*x+y*y;
    precise float lengthRay=sqrt(xy+1.f);
    precise float3 ray=float3(x,y,1.f)/lengthRay;
    return ray;
}
float sourceDistance(uint2 key,float3 ray)
{
    return key.y==2u?CameraDistance.w:min(metricZ(asfloat(key.x))/ray.z,CameraDistance.w);
}
float3 rayLight(float3 ray)
{
    float g=Medium.w,mu=clamp(dot(ray,SunDirection.xyz),-1.f,1.f);
    float phaseBase=1.f+g*g-2.f*g*mu;
    float phase=(1.f-g*g)/(12.5663706f*pow(abs(phaseBase),1.5f));
    return clamp(MediumTint.rgb*(AmbientRadiance.rgb+SunRadiance.rgb*phase),0.f,64.f);
}
bool validOptical(float4 field)
{
    return all((asuint(field)&0x7f800000u)!=0x7f800000u)
        &&rawNN4(field)&&all(field.rgb<=64.002f)&&field.a<=1.f;
}
bool tileMember(uint2 q,uint2 size,uint2 key)
{
    if(any(q>=size))return true;
    uint2 other;
    float4 ignored;
    return coherentPixel(q,other,ignored)&&all(other==key);
}
[numthreads(8,8,1)]
void CSFogReducedSeed(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy,halfSize=(size+1u)/2u;
    if(!extentValid(size)||any(id.xy>=halfSize))return;
    uint w,h;
    FogColor.GetDimensions(w,h);if(any(uint2(w,h)!=halfSize))return;
    OpticalDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=halfSize))return;
    FogColor[id.xy]=0.f;OpticalDiagnostic[id.xy]=0.f;
    if(!sourceSize(size)||!controlsValid())return;
    uint2 p=id.xy*2u,key;
    float4 original;
    if(!coherentPixel(p,key,original))return;
    // At an odd edge only actual in-bounds members are admitted. A differing
    // raw depth, sky class, front, invalid input or decomposition disqualifies
    // the whole seed; this is not an implicit scene/depth classification.
    if(!tileMember(p+uint2(1u,0u),size,key)
        ||!tileMember(p+uint2(0u,1u),size,key)
        ||!tileMember(p+1u,size,key))return;
    float3 ray=sourceRay(p,size),light=rayLight(ray);
    float farDistance=sourceDistance(key,ray);
    Integrated medium=clearMedium();
    uint samples=0u;
    precise float step=farDistance/float(ExtentSteps.z);
    [loop] for(uint k=0u;k<ExtentSteps.z;++k)
    {
        precise float a=float(k)*step;
        precise float b=(k+1u==ExtentSteps.z)?farDistance:float(k+1u)*step;
        segment(medium,a,b,ray,light,samples);
    }
    float4 optical=float4(medium.S,medium.T);
    if(samples!=ExtentSteps.z||!validOptical(optical))return;
    FogColor[id.xy]=optical;
    OpticalDiagnostic[id.xy]=tileKey(key);
}

// The body is a literal copy of the exact old full-resolution entry, including
// original-pixel initialization, invalid/front handling and raw alpha.
void fullFallback(uint3 id)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Background.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FrontLayer.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FrontDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FogColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OpticalDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SampleDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 original=Original.Load(int3(id.xy,0));uint4 raw=asuint(original);
    FogColor[id.xy]=baseValid(original)?asfloat(raw):0.f;OpticalDiagnostic[id.xy]=0.f;SampleDiagnostic[id.xy]=0.f;
    if(!baseValid(original)||!controlsValid())return;
    float4 back=Background.Load(int3(id.xy,0)),front=FrontLayer.Load(int3(id.xy,0)),m=SurfaceMask.Load(int3(id.xy,0));
    float bd=BackDepth.Load(int3(id.xy,0)),fd=FrontDepth.Load(int3(id.xy,0));
    if(!maskValid(m)||!composeKnown(original,back,front,rawOne(m.y)))return;
    bool sky=rawTwo(m.x),present=rawOne(m.y);
    if((sky&&!rawOne(bd))||(!sky&&!depthValid(bd))||(!present&&!rawOne(fd)))return;
    float coverage=present?front.a:0.f;
    if(!rawZero(coverage)&&(!depthValid(fd)||(!sky&&(asuint(fd)&0x7fffffffu)>=(asuint(bd)&0x7fffffffu))))return;
    precise float2 uv=(float2(id.xy)+.5f)/float2(size);
    precise float x=(uv.x*2.f-1.f)*Projection.z;
    precise float y=(uv.y*(-2.f)+1.f)*Projection.w;
    precise float xy=x*x+y*y;
    precise float lengthRay=sqrt(xy+1.f);
    precise float3 ray=float3(x,y,1.f)/lengthRay;
    float farDistance=sky?CameraDistance.w:min(metricZ(bd)/ray.z,CameraDistance.w);
    float nearDistance=rawZero(coverage)?0.f:min(metricZ(fd)/ray.z,farDistance);
    float g=Medium.w,mu=clamp(dot(ray,SunDirection.xyz),-1.f,1.f);
    // The admitted g in [-.5,.85] and mu in [-1,1] give
    // phaseBase >= (1-|g|)^2, about .0225 at the worst endpoint,
    // with ample margin after binary32 rounding.
    // abs is an identity here; give strict FXC the explicit pow domain.
    float phaseBase=1.f+g*g-2.f*g*mu;
    float phase=(1.f-g*g)/(12.5663706f*pow(abs(phaseBase),1.5f));
    float3 light=clamp(MediumTint.rgb*(AmbientRadiance.rgb+SunRadiance.rgb*phase),0.f,64.f);
    Integrated backMedium=clearMedium(),frontMedium=clearMedium();
    bool captured=rawZero(coverage);uint samples=0u;
    precise float step=farDistance/float(ExtentSteps.z);
    [loop] for(uint k=0u;k<ExtentSteps.z;++k)
    {
        precise float a=float(k)*step;
        precise float b=(k+1u==ExtentSteps.z)?farDistance:float(k+1u)*step;
        if(!captured&&nearDistance<=b)
        {
            segment(backMedium,a,nearDistance,ray,light,samples);
            frontMedium=backMedium;captured=true;
            segment(backMedium,nearDistance,b,ray,light,samples);
        }
        else segment(backMedium,a,b,ray,light,samples);
    }
    bool unchanged=rawZero(coverage)?neutral(backMedium):(rawOne(coverage)?neutral(frontMedium):(neutral(backMedium)&&neutral(frontMedium)));
    if(!unchanged)
    {
        float3 b=back.rgb*backMedium.T+backMedium.S;
        float3 f=front.rgb*frontMedium.T+frontMedium.S;
        float3 result=rawZero(coverage)?b:(rawOne(coverage)?f:b+(f-b)*coverage);
        FogColor[id.xy]=float4(clamp(result,0.f,64.f),asfloat(raw.a));
    }
    OpticalDiagnostic[id.xy]=float4(farDistance,nearDistance,backMedium.T,frontMedium.T);
    SampleDiagnostic[id.xy]=float4(float(samples),coverage,1.f,0.f);
}

bool addTap(uint2 p,uint weight,float4 key,inout float4 sum)
{
    if(weight==0u)return true;
    if(any(asuint(ReducedKey.Load(int3(p,0)))!=asuint(key)))return false;
    float4 optical=ReducedOptical.Load(int3(p,0));
    if(!validOptical(optical))return false;
    sum+=optical*float(weight);
    return true;
}
[numthreads(8,8,1)]
void CSFogReducedResolve(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy,halfSize=(size+1u)/2u;
    if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    FogColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OpticalDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SampleDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReducedOptical.GetDimensions(w,h);if(any(uint2(w,h)!=halfSize)){fullFallback(id);return;}
    ReducedKey.GetDimensions(w,h);if(any(uint2(w,h)!=halfSize)){fullFallback(id);return;}
    uint2 key;
    float4 original;
    if(!sourceSize(size)||!controlsValid()||!coherentPixel(id.xy,key,original))
    {
        fullFallback(id);return;
    }

    // Texel origins are actual even-pixel representative rays. Every nonzero
    // bilinear tap, including this pixel's own tile, must have the same valid
    // raw depth/sky class. Edge-clamped duplicate taps keep weights normalized.
    uint2 tile=id.xy/2u,edge=halfSize-1u,odd=id.xy&1u;
    float4 expected=tileKey(key),sum=0.f;
    bool a=addTap(tile,(2u-odd.x)*(2u-odd.y),expected,sum);
    bool b=addTap(min(tile+uint2(1u,0u),edge),odd.x*(2u-odd.y),expected,sum);
    bool c=addTap(min(tile+uint2(0u,1u),edge),(2u-odd.x)*odd.y,expected,sum);
    bool d=addTap(min(tile+1u,edge),odd.x*odd.y,expected,sum);
    float4 optical=sum*.25f;
    if(!(a&&b&&c&&d)||!validOptical(optical)){fullFallback(id);return;}

    uint4 raw=asuint(original);
    FogColor[id.xy]=rawOne(optical.a)&&all(optical.rgb==0.f)
        ? asfloat(raw)
        : float4(clamp(original.rgb*optical.a+optical.rgb,0.f,64.f),asfloat(raw.a));
    OpticalDiagnostic[id.xy]=float4(sourceDistance(key,sourceRay(id.xy,size)),0.f,optical.a,1.f);
    // x = current pixel's actual full-fallback intervals; w = used half field.
    // The independently counted half intervals live in the seed key's w.
    SampleDiagnostic[id.xy]=float4(0.f,0.f,1.f,1.f);
}
