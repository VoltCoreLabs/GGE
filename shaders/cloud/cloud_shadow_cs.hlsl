// Original GGE, MIT. Additive owned direct-light cloud shadow lab.
// Exactly reuse the existing P06.1 weather density/hash/advected world field
// instead of maintaining a second implementation. Only CSCloudShadow is built;
// the old declared resources/entry are unreachable and must not reflect.
#define GGE_CLOUD_WEATHER_REFERENCE 1
#include "cloud_volume_cs.hlsl"
cbuffer ShadowReceiver : register(b1)
{
    float4 ReceiverProjection;
    float4 ShadowStrength; // strength, reserved raw zero xyz remainder
};
// t0/t1 and u0/u1 belong to the unreachable included march entry.
Texture2D<float4> OwnedOriginal : register(t2);
Texture2D<float4> OwnedSunDirect : register(t3);
Texture2D<float> NativeDepth : register(t4);
Texture2D<float4> NativeNormal : register(t5);
Texture2D<float4> ReceiverMask : register(t6);
RWTexture2D<float4> ShadowColor : register(u2);
RWTexture2D<float4> ShadowOptical : register(u3);
RWTexture2D<float4> ShadowDiagnostic : register(u4);
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool normalOrZero1(float x){uint b=asuint(x)&0x7fffffffu;return b==0u||b>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
float orderedDot(float3 a,float3 b){precise float x=a.x*b.x;precise float y=a.y*b.y;precise float z=a.z*b.z;precise float xy=x+y;precise float dotValue=xy+z;return dotValue;}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool directValid(float4 d,float4 base){return baseValid(d)&&rawZero(d.w)&&normalOrZero3(d.rgb)&&all((asuint(d.rgb)&0x7fffffffu)<=(asuint(base.rgb)&0x7fffffffu));}
bool receiverValid(float4 m){return rawOne(m.x)&&rawZero(m.y)&&rawOne(m.z)&&rawZero(m.w);}
bool settingsValid()
{
    // Match old binary32 empty/peak guards plus raw control representation.
    return validSettings()&&validWeather()&&rawNN1(OriginTime.w)&&rawNN1(BoxMinExtinction.w)&&rawNN1(BoxMaxVariation.w)
        &&rawZero(WindScale.y)&&rawNN4(SunRadiance)&&rawZero(SunRadiance.w)&&rawNN4(Ambient)&&rawZero(Ambient.w)
        &&rawNN1(WeatherShape.x)&&rawNN1(WeatherShape.y)&&weatherThreshold()!=1.f&&weatherPeak()>=MinNormal
        &&SunDirectionG.y>=MinNormal&&(ExtentStepsSeed.z==16u||ExtentStepsSeed.z==32u||ExtentStepsSeed.z==64u)
        &&all(isfinite(ReceiverProjection))&&ReceiverProjection.x>=.05f&&ReceiverProjection.x<=10.f
        &&ReceiverProjection.y>ReceiverProjection.x+.01f&&ReceiverProjection.y<=1024.f&&ReceiverProjection.y/ReceiverProjection.x<=4096.f
        &&all(ReceiverProjection.zw>=.05f)&&all(ReceiverProjection.zw<=2.f)
        &&all(isfinite(ShadowStrength))&&ShadowStrength.x>=MinNormal&&ShadowStrength.x<=1.f
        &&rawZero(ShadowStrength.y)&&rawZero(ShadowStrength.z)&&rawZero(ShadowStrength.w);
}
float metricZ(float d){precise float r=ReceiverProjection.x/ReceiverProjection.y;precise float q=1.f-r;precise float v=d*q;precise float z=ReceiverProjection.x/(1.f-v);return z;}
float3 worldAt(uint2 ip,float z)
{
    precise float2 uv=(float2(ip)+.5f)/float2(ExtentStepsSeed.xy);
    precise float2 ndc=uv*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float2 xy=ndc*ReceiverProjection.zw*z;
    precise float3 world=OriginTime.xyz+float3(xy,z);return world;
}
// Same finite box/parallel convention as original clipRay, but the explicit
// native ground receiver position replaces the camera origin per pixel.
bool clipSun(float3 origin,float3 direction,out float entry,out float exit)
{
    entry=0.f;exit=MaxDistance;
    [loop] for(uint i=0u;i<3u;++i)
    {
        float o=origin[i],a=BoxMinExtinction[i],b=BoxMaxVariation[i];
        if(abs(direction[i])<MinNormal){if(o<a||o>b)return false;}
        else{float x=(a-o)/direction[i],y=(b-o)/direction[i];entry=max(entry,min(x,y));exit=min(exit,max(x,y));}
        if(exit<=entry)return false;
    }
    return exit>entry;
}
[numthreads(8,8,1)]
void CSCloudShadow(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentStepsSeed.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    OwnedOriginal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedSunDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    NativeDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    NativeNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReceiverMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ShadowColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ShadowOptical.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ShadowDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 base=OwnedOriginal.Load(int3(id.xy,0));uint4 raw=asuint(base);
    ShadowColor[id.xy]=baseValid(base)?asfloat(raw):0.f;ShadowOptical[id.xy]=float4(0.f,0.f,1.f,0.f);ShadowDiagnostic[id.xy]=0.f;
    if(!baseValid(base)||!settingsValid())return;
    float4 d=OwnedSunDirect.Load(int3(id.xy,0)),n=NativeNormal.Load(int3(id.xy,0)),m=ReceiverMask.Load(int3(id.xy,0));
    float deviceDepth=NativeDepth.Load(int3(id.xy,0));
    if(!receiverValid(m)||!rawOne(n.w)||!unitVector(n.xyz)||!isfinite(deviceDepth)||!rawNN1(deviceDepth)||deviceDepth>=1.f
        ||!directValid(d,base)||all((asuint(d.rgb)&0x7fffffffu)==0u)||orderedDot(n.xyz,SunDirectionG.xyz)<=0.f)return;
    precise float3 origin=worldAt(id.xy,metricZ(deviceDepth));if(origin.y>=BoxMinExtinction.y)return;
    ShadowDiagnostic[id.xy]=float4(1.f,0.f,0.f,0.f);
    float entry,exit;if(!clipSun(origin,SunDirectionG.xyz,entry,exit))return;
    float tau=0.f;float step=(exit-entry)/float(ExtentStepsSeed.z);
    [loop] for(uint i=0u;i<64u;++i)
    {
        if(i>=ExtentStepsSeed.z)break;
        float t=entry+(float(i)+.5f)*step;
        // Exact existing P06.1b density (hash/shape/wind/seed), no variants.
        tau+=extinction(origin+t*SunDirectionG.xyz)*step;
    }
    float T=exp(-tau);
    float opacity=tau<.001f?tau*(1.f-.5f*tau):1.f-T;
    uint4 result=raw;
    [unroll] for(uint k=0u;k<3u;++k){precise float delta=d[k]*opacity*ShadowStrength.x;if(delta>=MinNormal)result[k]=asuint(max(asfloat(raw[k])-delta,0.f));}
    ShadowColor[id.xy]=asfloat(result);ShadowOptical[id.xy]=float4(entry,exit,T,float(ExtentStepsSeed.z));
    ShadowDiagnostic[id.xy]=float4(1.f,1.f,any(result.rgb!=raw.rgb)?1.f:0.f,0.f);
}
