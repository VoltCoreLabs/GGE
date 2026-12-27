// Original GGE, MIT. Distinct current spatial cloud lab. The weather density,
// midpoint and phase equations are the reviewed standalone reference equations.
#define GGE_CLOUD_WEATHER_REFERENCE 1
cbuffer CloudReduced : register(b0)
{
    float4 OriginTime;
    float4 BoxMinExtinction;
    float4 BoxMaxVariation;
    float4 WindScale;
    float4 SunDirectionG;
    float4 SunRadiance;
    float4 Ambient;
    uint4 ExtentStepsSeed;
    float4 WeatherShape;
    float4 CameraRightTanX;
    float4 CameraUpTanY;
    float4 CameraForwardReserved;
};
static const float MaxDistance = 100000.0;
static const float MinNormal = 1.17549435e-38;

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
#ifdef GGE_CLOUD_WEATHER_REFERENCE
bool validWeather()
{
    return all(isfinite(WeatherShape)) &&
           all(WeatherShape.xy >= 0.0f) && all(WeatherShape.xy <= 1.0f) &&
           WeatherShape.z >= 0.125f && WeatherShape.z <= 0.1875f &&
           WeatherShape.w >= 0.09375f && WeatherShape.w <= 0.25f;
}
// Explicit binary32 admission operations shared with the density field. Do not
// reassociate the threshold or peak product past a mask/shape multiplier.
float weatherThreshold()
{
    precise float threshold = 1.0f - WeatherShape.x;
    return threshold;
}
float weatherPeak()
{
    precise float peak = BoxMinExtinction.w * WeatherShape.y;
    return peak;
}
#endif
bool clipRay(float3 d, float distance, out float entry, out float exit)
{
    entry = 0.0;
    exit = distance;
    [loop] for (uint i = 0u; i < 3u; ++i)
    {
        float o = OriginTime[i];
        float a = BoxMinExtinction[i], b = BoxMaxVariation[i];
        // Avoid division by subnormal or zero. Large finite t (or infinity) from near-parallel
        // normal components can safely be clipped by [0, finite distance].
        [branch] if (abs(d[i]) < MinNormal)
        {
            if (o < a || o > b) return false;
        }
        else
        {
            float x = (a - o) / d[i], y = (b - o) / d[i];
            entry = max(entry, min(x,y));
            exit = min(exit, max(x,y));
        }
        if (exit <= entry) return false;
    }
    return exit > entry;
}

float lattice(int3 cell)
{
    uint3 c = asuint(cell);
    uint h = ExtentStepsSeed.w ^ (c.x * 0x9e3779b9u) ^ (c.y * 0x85ebca6bu) ^ (c.z * 0xc2b2ae35u);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    h *= 0x846ca68bu;
    h ^= h >> 16;
    return float(h >> 8) / 16777215.0;
}
float noise3(float3 q)
{
    int3 cell = int3(floor(q));
    float3 w = frac(q);
    w = w * w * (3.0 - 2.0 * w);
    float x00 = lerp(lattice(cell), lattice(cell + int3(1,0,0)), w.x);
    float x10 = lerp(lattice(cell + int3(0,1,0)), lattice(cell + int3(1,1,0)), w.x);
    float x01 = lerp(lattice(cell + int3(0,0,1)), lattice(cell + int3(1,0,1)), w.x);
    float x11 = lerp(lattice(cell + int3(0,1,1)), lattice(cell + int3(1,1,1)), w.x);
    return lerp(lerp(x00,x10,w.y), lerp(x01,x11,w.y), w.z);
}
#ifdef GGE_CLOUD_WEATHER_REFERENCE
float weatherExtinction(float3 p, out uint detailPath)
#else
float extinction(float3 p)
#endif
{
    float3 q = (p - WindScale.xyz * OriginTime.w) * WindScale.w;
    float height = saturate((p.y - BoxMinExtinction.y) / (BoxMaxVariation.y - BoxMinExtinction.y));
#ifdef GGE_CLOUD_WEATHER_REFERENCE
    // A broad horizontal coverage field and a finer 3D detail field travel in the same
    // advected coordinate system. The fixed lattice plane keeps their roles separate without
    // introducing a weather-dependent seed, offset, or screen-space mask.
    float broad = noise3(float3(q.x * 0.25f, 11.0f, q.z * 0.25f));
    float edge = saturate((broad - weatherThreshold()) / WeatherShape.z);
    float mask = edge * edge * (3.0f - 2.0f * edge);
    float vertical = smoothstep(0.0f, WeatherShape.w, height) *
                     smoothstep(0.0f, WeatherShape.w, 1.0f - height);
    detailPath = 0u; // actual detail field evaluation
    float detail = 1.0f;
#ifndef GGE_CLOUD_UNCONDITIONAL_DETAIL
    // Broad mask is nonnegative (the square also canonicalizes zero). With
    // admitted finite controls/world point, the original finite nonnegative
    // product is exactly +0 when the broad mask is zero. No 3D detail needed.
    if (mask == 0.f) detailPath = 1u;
    // The existing lerp at zero variation is exactly 1. Both skips can use
    // the same identity detail factor without changing the product below.
    else if (BoxMaxVariation.w == 0.f) detailPath = 2u;
    [branch] if (detailPath == 0u)
#endif
    {
        detail = lerp(1.0f, smoothstep(0.2f, 0.8f, noise3(q)), BoxMaxVariation.w);
    }
    // Literal original multiplication order in all modes; no approximate cutoff.
    return weatherPeak() * mask * vertical * detail;
#else
    float vertical = smoothstep(0.0, 0.15, height) * smoothstep(0.0, 0.15, 1.0 - height);
    float field = vertical * smoothstep(0.2, 0.8, noise3(q));
    return BoxMinExtinction.w * lerp(1.0, field, BoxMaxVariation.w);
#endif
}
#ifdef GGE_CLOUD_WEATHER_REFERENCE
float extinction(float3 p)
{
    uint detailPath;
    return weatherExtinction(p, detailPath);
}
#endif

float orderedDot3(float3 a,float3 b)
{
    precise float v=(a.x*b.x+a.y*b.y)+a.z*b.z;
    return v;
}
bool validCamera()
{
    float3 r=CameraRightTanX.xyz,u=CameraUpTanY.xyz,f=CameraForwardReserved.xyz;
    return unitVector(r)&&unitVector(u)&&unitVector(f)&&
        isfinite(CameraRightTanX.w)&&CameraRightTanX.w>=.05f&&CameraRightTanX.w<=2.f&&
        isfinite(CameraUpTanY.w)&&CameraUpTanY.w>=.05f&&CameraUpTanY.w<=2.f&&
        CameraForwardReserved.w==0.f&&abs(orderedDot3(r,u))<=1e-4f&&
        abs(orderedDot3(r,f))<=1e-4f&&abs(orderedDot3(u,f))<=1e-4f&&
        orderedDot3(cross(r,u),f)>=.9999f;
}
bool activeControls()
{
    return validSettings()&&validWeather()&&validCamera()&&
        ExtentStepsSeed.x*ExtentStepsSeed.y<=262144u&&
        (ExtentStepsSeed.z==16u||ExtentStepsSeed.z==32u||ExtentStepsSeed.z==64u)&&
        weatherThreshold()!=1.f&&weatherPeak()>=MinNormal;
}
float3 cameraRay(float2 center)
{
    precise float2 ndc=center/float2(ExtentStepsSeed.xy)*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float3 ray=CameraForwardReserved.xyz+ndc.x*CameraRightTanX.w*CameraRightTanX.xyz+
        ndc.y*CameraUpTanY.w*CameraUpTanY.xyz;
    return ray/sqrt(orderedDot3(ray,ray));
}
bool currentSky(float4 ray,float2 center)
{
    float3 expected=cameraRay(center);
    return asuint(ray.w)==asuint(MaxDistance)&&unitVector(ray.xyz)&&unitVector(expected)&&
        all(abs(ray.xyz-expected)<=2e-5f);
}
bool endpointNear(float3 a,float ta,float3 b,float tb)
{
    precise float dt=abs(ta-tb);
    precise float cap=max(.05f,.02f*min(ta,tb));
    precise float3 delta=(ta*a-tb*b)*WindScale.w;
    return dt<=cap&&orderedDot3(delta,delta)<=.0625f;
}
bool segmentNear(float3 a,float ea,float xa,float3 b,float eb,float xb)
{
    return endpointNear(a,ea,b,eb)&&endpointNear(a,xa,b,xb);
}
float marchTau(float3 ray,float entry,float exit)
{
    float tau=0.f;
    float interval=exit-entry;
    const float step=interval/float(ExtentStepsSeed.z);
    [loop] for(uint n=0u;n<64u;++n)
    {
        if(n>=ExtentStepsSeed.z)break;
        float t=entry+(float(n)+0.5)*step;
        float optical=extinction(OriginTime.xyz+t*ray)*step;
        tau+=optical;
    }
    return tau;
}
float4 composeTau(float4 source,float3 ray,float tau,out float transmittance)
{
    transmittance=exp(-tau);
    float opacity=tau<0.001?tau*(1.0-0.5*tau):1.0-transmittance;
    float g=SunDirectionG.w;
    float mu=clamp(dot(ray,SunDirectionG.xyz),-1.0,1.0);
    float denominator=1.0+g*g-2.0*g*mu;
    float phase=(1.0-g*g)/(12.566370614359172*denominator*sqrt(denominator));
    float3 scatter=opacity*(Ambient.rgb+phase*SunRadiance.rgb);
    return float4(transmittance*source.rgb+scatter,source.a);
}
