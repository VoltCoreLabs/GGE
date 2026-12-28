// Original GGE, MIT. Explicit owned sun-disk boundary radiance addition.
// The owner separately attests the entire current visible original sky lane
// and its known boundary are sunless; no inference or physical calibration.
cbuffer WeatherLight : register(b0)
{
    float4 DirectCoefficient; // RGB, reserved zero
    float4 AmbientCoefficient;
    float4 SkyCoefficient;
    uint4 ExtentReserved; // width, height, reserved zero
    float4 SunDirectionRayleighDensity;
    float4 SunIrradianceMieDensity;
    float4 AmbientRadianceReserved;
    float4 DiskRadianceReserved; // explicit sunless-boundary addition, RGB radiance, reserved zero
    float4 DiskChordSupport; // inner/outer squared chord thresholds, reserved zero
};
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedDirect : register(t1);
Texture2D<float4> OwnedAmbient : register(t2);
Texture2D<float4> OwnedBoundarySky : register(t3);
Texture2D<float4> SurfaceMask : register(t4); // geometry, sky, valid, reserved
Texture2D<float> DeviceDepth : register(t5);
Texture2D<float4> OwnedSkyRay : register(t6);
Texture2D<float4> AtmosphereReference : register(t7); // actual current native old112 color
Texture2D<float4> AtmosphereDiagnostic : register(t8); // actual current old valid/class/change
RWTexture2D<float4> WeatherColor : register(u0);
static const float MinPositiveNormal=1.17549435e-38f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool normalOrZero1(float x){uint u=asuint(x)&0x7fffffffu;return u==0u||u>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
bool componentValid(float4 c){return all(isfinite(c))&&rawNN(c)&&all(c.rgb<=64.f)&&normalOrZero3(c.rgb)&&rawZero(c.w);}
bool coeffValid(float4 c){return all(isfinite(c))&&rawNN(c)&&all(c.rgb<=2.f)&&normalOrZero3(c.rgb)&&rawZero(c.w);}
bool maskValid(float4 m){return rawOne(m.z)&&rawZero(m.w)&&((rawOne(m.x)&&rawZero(m.y))||(rawZero(m.x)&&rawOne(m.y)));}
float orderedDot(float3 a,float3 b){precise float x=a.x*b.x;precise float y=a.y*b.y;precise float z=a.z*b.z;precise float xy=x+y;precise float d=xy+z;return d;}
bool unitValid(float3 n){return all(isfinite(n))&&all(abs(n)<=1.f)&&normalOrZero3(n)&&abs(orderedDot(n,n)-1.f)<=1e-4f;}
bool densityValid(float x){return rawZero(x)||(isfinite(x)&&rawNN1(x)&&x>=.01f&&x<=2.f);}
bool radianceValid(float3 v,float cap){return all(isfinite(v))&&rawNN1(v.x)&&rawNN1(v.y)&&rawNN1(v.z)&&normalOrZero3(v)&&all(v<=cap);}
bool atmosphereValid()
{
    return unitValid(SunDirectionRayleighDensity.xyz)&&densityValid(SunDirectionRayleighDensity.w)
        &&radianceValid(SunIrradianceMieDensity.xyz,8.f)&&densityValid(SunIrradianceMieDensity.w)
        &&radianceValid(AmbientRadianceReserved.xyz,4.f)&&rawZero(AmbientRadianceReserved.w);
}
bool rayValid(float4 r){
    return unitValid(r.xyz)&&rawNN1(r.y)&&isfinite(r.w)&&rawNN1(r.w)&&normalOrZero1(r.w)&&!rawZero(r.w)&&r.w<=1.f;
}
float airMass(float y){float mu=saturate(y);return 1.f/sqrt(mu*mu+.0225f*(1.f-mu*mu));}

bool diskControlsValid()
{
    return radianceValid(DiskRadianceReserved.xyz,64.f)&&rawZero(DiskRadianceReserved.w)&&
        DiskChordSupport.x>=.00000099f&&DiskChordSupport.y<=.0009f&&
        normalOrZero1(DiskChordSupport.x)&&normalOrZero1(DiskChordSupport.y)&&
        isfinite(DiskChordSupport.x)&&isfinite(DiskChordSupport.y)&&
        DiskChordSupport.y-DiskChordSupport.x>=.000001f&&
        rawZero(DiskChordSupport.z)&&rawZero(DiskChordSupport.w);
}
uint addedLane(uint rawOld,float incident,float gain,float transmittance,float weight)
{
    if(rawZero(incident)||rawZero(gain)||weight<=0.f)return rawOld;
    precise float delta=((incident*gain)*transmittance)*weight;
    if(!isfinite(delta)||delta<MinPositiveNormal)return rawOld;
    float old=asfloat(rawOld);
    precise float sum=old+delta;
    float next=min(64.f,sum);
    return next>old?asuint(next):rawOld;
}
[numthreads(8,8,1)]
void CSWeatherSolarDisk(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentReserved.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedBoundarySky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedSkyRay.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    AtmosphereReference.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    AtmosphereDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WeatherColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 base=LinearBase.Load(int3(id.xy,0)),old=AtmosphereReference.Load(int3(id.xy,0));
    uint4 raw=asuint(old);
    // Exact actual previous native output is the raw fallback, including
    // geometry, invalid source diagnostics and every unchanged channel.
    WeatherColor[id.xy]=asfloat(raw);
    if(!baseValid(base)||!baseValid(old)||asuint(base.a)!=raw.a||
       any(ExtentReserved.zw!=0u)||!coeffValid(DirectCoefficient)||!coeffValid(AmbientCoefficient)||
       !coeffValid(SkyCoefficient)||!atmosphereValid()||!diskControlsValid())return;
    uint4 diagnostic=asuint(AtmosphereDiagnostic.Load(int3(id.xy,0)));
    bool changed=any(asuint(base.rgb)!=raw.rgb);
    if(diagnostic.x!=asuint(1.f)||diagnostic.y!=asuint(2.f)||
        diagnostic.z!=(changed?asuint(1.f):0u)||diagnostic.w!=0u)return;
    float4 sky=OwnedBoundarySky.Load(int3(id.xy,0)),m=SurfaceMask.Load(int3(id.xy,0));
    float depth=DeviceDepth.Load(int3(id.xy,0));
    float4 d=OwnedDirect.Load(int3(id.xy,0)),a=OwnedAmbient.Load(int3(id.xy,0));
    float4 ray=OwnedSkyRay.Load(int3(id.xy,0));
    if(!maskValid(m)||!rawZero(m.x)||!rawOne(m.y)||!rawOne(depth)||
        !zero4(d)||!zero4(a)||!componentValid(sky)||
        any((asuint(sky.rgb)&0x7fffffffu)>(asuint(base.rgb)&0x7fffffffu))||!rayValid(ray)||
        SunDirectionRayleighDensity.y<=0.f)return;
    // Already qualified near-unit actual directions. Normalize only for
    // angular support; old air mass and horizon use their original values.
    precise float3 actualRay=ray.xyz/sqrt(orderedDot(ray.xyz,ray.xyz));
    precise float3 sun=SunDirectionRayleighDensity.xyz/
        sqrt(orderedDot(SunDirectionRayleighDensity.xyz,SunDirectionRayleighDensity.xyz));
    precise float3 diff=actualRay-sun;
    precise float chord2=orderedDot(diff,diff);
    if(!isfinite(chord2)||chord2>=DiskChordSupport.y)return;
    precise float q=saturate((DiskChordSupport.y-chord2)/(DiskChordSupport.y-DiskChordSupport.x));
    precise float mask=q*q*(3.f-2.f*q);
    float v=saturate(SunDirectionRayleighDensity.y/.04f);
    float visibility=v*v*(3.f-2.f*v);
    // Same old optical depths and view-path air mass. Zero density is
    // transmission one, but only in this distinct explicitly opted-in mode.
    float3 tauR=float3(.062f,.12f,.29f)*SunDirectionRayleighDensity.w;
    float tauM=.08f*SunIrradianceMieDensity.w;
    float3 T=exp(-(tauR+tauM)*airMass(ray.y));
    precise float weight=(ray.w*mask)*visibility;
    // Boundary radiance uses the sky coefficient ONCE, never a second
    // direct/ambient gain or the separate directional irradiance source.
    WeatherColor[id.xy]=asfloat(uint4(
        addedLane(raw.x,DiskRadianceReserved.x,SkyCoefficient.x,T.x,weight),
        addedLane(raw.y,DiskRadianceReserved.y,SkyCoefficient.y,T.y,weight),
        addedLane(raw.z,DiskRadianceReserved.z,SkyCoefficient.z,T.z,weight),raw.w));
}
