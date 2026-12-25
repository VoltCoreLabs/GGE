// Original GGE, MIT. Explicit owned component-only solar/weather light coefficients.
// No inferred game weather, exposure, fog, precipitation, HUD, or color grading.
cbuffer WeatherLight : register(b0)
{
    float4 DirectCoefficient; // RGB, reserved zero
    float4 AmbientCoefficient;
    float4 SkyCoefficient;
    uint4 ExtentReserved; // width, height, reserved zero
};
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedDirect : register(t1);
Texture2D<float4> OwnedAmbient : register(t2);
Texture2D<float4> OwnedSky : register(t3);
Texture2D<float4> SurfaceMask : register(t4); // geometry, sky, valid, reserved
Texture2D<float> DeviceDepth : register(t5);
RWTexture2D<float4> WeatherColor : register(u0);
RWTexture2D<float4> Diagnostic : register(u1); // valid, geometry=1/sky=2, changed, reserved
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
bool depthValid(float d){return isfinite(d)&&rawNN1(d)&&d<1.f;}
bool componentFits(float a,float b,float base)
{
    // Exact magnitude comparison; larger >= half-base implies exact nonnegative
    // Sterbenz subtraction. If a valid nonzero normal residual is needed, the
    // subtraction can never grant permission by flushing a subnormal residual.
    float hi=max(a,b),lo=min(a,b);uint hb=asuint(hi)&0x7fffffffu,lb=asuint(lo)&0x7fffffffu,bb=asuint(base)&0x7fffffffu;
    if(hb>bb)return false;
    if(lb==0u||hi<base*.5f)return true;
    precise float rem=base-hi;
    return lb<=(asuint(rem)&0x7fffffffu);
}
[numthreads(8,8,1)]
void CSWeatherLight(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentReserved.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WeatherColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 base=LinearBase.Load(int3(id.xy,0));uint4 raw=asuint(base);
    WeatherColor[id.xy]=baseValid(base)?asfloat(raw):0.f;Diagnostic[id.xy]=0.f;
    if(!baseValid(base)||any(ExtentReserved.zw!=0u)||!coeffValid(DirectCoefficient)||!coeffValid(AmbientCoefficient)||!coeffValid(SkyCoefficient))return;
    float4 d=OwnedDirect.Load(int3(id.xy,0)),a=OwnedAmbient.Load(int3(id.xy,0)),sky=OwnedSky.Load(int3(id.xy,0)),m=SurfaceMask.Load(int3(id.xy,0));
    float depth=DeviceDepth.Load(int3(id.xy,0));
    if(!maskValid(m)||!componentValid(d)||!componentValid(a)||!componentValid(sky))return;
    bool surface=m.x==1.f;
    if(surface)
    {
        if(!depthValid(depth)||!zero4(sky))return;
        [unroll] for(uint k=0u;k<3u;++k){if(!componentFits(d[k],a[k],base[k]))return;}
    }
    else
    {
        if(!rawOne(depth)||!zero4(d)||!zero4(a)||any((asuint(sky.rgb)&0x7fffffffu)>(raw.rgb&0x7fffffffu)))return;
    }
    uint4 output=raw;
    [unroll] for(uint k=0u;k<3u;++k)
    {
        precise float delta=surface?d[k]*(DirectCoefficient[k]-1.f)+a[k]*(AmbientCoefficient[k]-1.f):sky[k]*(SkyCoefficient[k]-1.f);
        // No arithmetic on unchanged per-channel or alpha raw base bits.
        if(abs(delta)>=MinPositiveNormal)output[k]=asuint(clamp(asfloat(raw[k])+delta,0.f,64.f));
    }
    WeatherColor[id.xy]=asfloat(output);
    Diagnostic[id.xy]=float4(1.f,surface?1.f:2.f,any(output.rgb!=raw.rgb)?1.f:0.f,0.f);
}
