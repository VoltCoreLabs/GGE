// Original GGE, MIT. Owned finite perspective participating-medium reference.
// Explicit known sky, actual opaque depth and separate authored front coverage.
cbuffer FogVolume : register(b0)
{
    float4 Projection;
    float4 CameraDistance;
    float4 Medium;
    float4 SunDirection;
    float4 SunRadiance;
    float4 AmbientRadiance;
    float4 MediumTint;
    uint4 ExtentSteps;
};
Texture2D<float4> Original : register(t0);
Texture2D<float4> Background : register(t1);
Texture2D<float> BackDepth : register(t2);
Texture2D<float4> FrontLayer : register(t3);
Texture2D<float> FrontDepth : register(t4);
Texture2D<float4> SurfaceMask : register(t5);
RWTexture2D<float4> FogColor : register(u0);
RWTexture2D<float4> OpticalDiagnostic : register(u1);
RWTexture2D<float4> SampleDiagnostic : register(u2);
static const float MinPositiveNormal=1.17549435e-38f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool rawTwo(float x){return asuint(x)==0x40000000u;}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool normalOrZero1(float x){uint u=asuint(x)&0x7fffffffu;return u==0u||u>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
bool lightValid(float4 c,float cap){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=cap)&&normalOrZero3(c.rgb)&&rawZero(c.w);}
bool depthValid(float d){return isfinite(d)&&rawNN1(d)&&d<1.f;}
bool maskValid(float4 m){return (rawOne(m.x)||rawTwo(m.x))&&(rawZero(m.y)||rawOne(m.y))&&rawOne(m.z)&&rawZero(m.w);}
bool controlsValid()
{
    precise float x2=SunDirection.x*SunDirection.x;
    precise float y2=SunDirection.y*SunDirection.y;
    precise float z2=SunDirection.z*SunDirection.z;
    precise float xy=x2+y2;
    precise float norm=xy+z2;
    precise float delta=norm-1.f;
    return all(isfinite(Projection))&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&Projection.y<=1024.f
        &&Projection.y/Projection.x<=4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)
        &&all(isfinite(CameraDistance))&&all(abs(CameraDistance.xyz)<=1024.f)&&CameraDistance.w>=5.f&&CameraDistance.w<=512.f
        &&all(isfinite(Medium))&&Medium.x>=MinPositiveNormal&&Medium.x<=.15f&&rawNN1(Medium.y)&&Medium.y<=2.f&&abs(Medium.z)<=1024.f&&Medium.w>=-.5f&&Medium.w<=.85f
        &&all(isfinite(SunDirection))&&all(abs(SunDirection.xyz)<=1.f)&&abs(delta)<=1e-4f&&rawZero(SunDirection.w)
        &&lightValid(SunRadiance,16.f)&&lightValid(AmbientRadiance,16.f)&&lightValid(MediumTint,1.f)
        &&(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)&&ExtentSteps.w==0u;
}
float canonicalArithmetic(float x){return (asuint(x)&0x7fffffffu)<0x00800000u?0.f:x;}
float3 canonical3(float3 x){return float3(canonicalArithmetic(x.x),canonicalArithmetic(x.y),canonicalArithmetic(x.z));}
bool composeKnown(float4 original,float4 back,float4 front,bool present)
{
    if(!baseValid(back)||!baseValid(front))return false;
    float4 expected=back;
    if(!present){if(!zero4(front))return false;}
    else
    {
        if(!normalOrZero1(front.a))return false;
        if(rawOne(front.a))expected.rgb=front.rgb;
        else if(!rawZero(front.a))
        {
            if(!normalOrZero3(back.rgb)||!normalOrZero3(front.rgb))return false;
            precise float3 difference=canonical3(front.rgb-back.rgb);
            precise float3 weighted=canonical3(difference*front.a);
            precise float3 mixed=canonical3(back.rgb+weighted);
            expected.rgb=mixed;
        }
    }
    return all(asuint(expected)==asuint(original));
}
float metricZ(float d)
{
    precise float ratio=Projection.x/Projection.y;
    precise float shape=1.f-ratio;
    precise float scaled=d*shape;
    precise float denom=1.f-scaled;
    return Projection.x/denom;
}
struct Integrated{float T;float3 S;};
Integrated clearMedium(){Integrated x;x.T=1.f;x.S=0.f;return x;}
void segment(inout Integrated x,float a,float b,float3 ray,float3 light,inout uint samples)
{
    if(b<=a)return;
    ++samples;
    float mid=.5f*(a+b);
    float height=max(CameraDistance.y+ray.y*mid-Medium.z,0.f);
    float sigma=Medium.x*exp(-Medium.y*height);
    float attenuation=exp(-sigma*(b-a));
    x.S+=light*(x.T*(1.f-attenuation));
    x.T*=attenuation;
}
bool neutral(Integrated x){return rawOne(x.T)&&all(x.S==0.f);}
[numthreads(8,8,1)]
void CSFogVolume(uint3 id:SV_DispatchThreadID)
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
