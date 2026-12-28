// Original GGE, MIT. Current owned horizon-inspired ambient visibility.
// Screen-space metric samples are evidence, not a complete occluder field.
// Repeated samples in one real tangent azimuth sector cannot accumulate.
#include "ao_common.hlsli"
cbuffer HorizonAo : register(b0)
{
    float4 Projection;
    float4 Metric; // radius metres, elevation bias, strength, reserved zero
    uint4 ExtentKernel; // extent, fixed 8 directions and 4 rings
};
Texture2D<float4> Original : register(t0);
Texture2D<float> DeviceDepth : register(t1);
Texture2D<float4> WorldNormal : register(t2);
Texture2D<float4> UnoccludedAmbient : register(t3);
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> HorizonFactor : register(u1); // visibility, positive taps (duplicates possible), positive sectors, valid receiver

static const float MinNormal = 1.17549435e-38f;
static const float Diagonal = .7071067811865475f;
static const float2 Dir[8]={float2(1,0),float2(0,1),float2(-1,0),float2(0,-1),
 float2(Diagonal,Diagonal),float2(-Diagonal,Diagonal),float2(-Diagonal,-Diagonal),float2(Diagonal,-Diagonal)};
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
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
bool sourceValid(float4 c)
{
    return rawBound(c.x,64.f)&&rawBound(c.y,64.f)&&rawBound(c.z,64.f)&&rawBound(c.w,1.f);
}
bool ambientValid(float4 a,uint3 original)
{
    return normalOrZeroBound(a.x,64.f)&&normalOrZeroBound(a.y,64.f)&&normalOrZeroBound(a.z,64.f)&&rawZero(a.w)&&
           all((asuint(a.rgb)&0x7fffffffu)<=(original&0x7fffffffu));
}
bool controlsValid()
{
    return validProjection(Projection)&&rawFinite(Metric.x)&&Metric.x>=.05f&&Metric.x<=5.f&&
      normalOrZeroBound(Metric.y,.25f)&&normalOrZeroBound(Metric.z,1.f)&&!rawZero(Metric.z)&&rawZero(Metric.w)&&
      all(ExtentKernel.zw==uint2(8,4));
}
bool depthQualified(float d){return rawBound(d,1.f)&&!rawOne(d);}
bool normalQualified(float4 n){return validNormal(n)&&rawOne(n.w);}
uint occludedLane(uint bits,float ambient,float visibility)
{
    if(rawZero(ambient)||rawOne(visibility))return bits;
    precise float base=asfloat(bits);
    precise float residual=max(base-ambient,0.f);
    // A genuinely positive tiny residual or attenuated ambient may flush
    // to zero in SM5. Refuse the lane rather than erase known contribution.
    if((bits&0x7fffffffu)>(asuint(ambient)&0x7fffffffu)&&
       (asuint(residual)&0x7fffffffu)<0x00800000u)return bits;
    precise float attenuated=ambient*visibility;
    if((asuint(attenuated)&0x7fffffffu)<0x00800000u)return bits;
    precise float filtered=residual+attenuated;
    precise float candidate=min(base,max(residual,filtered));
    if(!rawFinite(candidate)||(asuint(candidate)&0x7fffffffu)<0x00800000u||candidate>=base)return bits;
    return asuint(candidate);
}
[numthreads(8,8,1)]
void CSHorizonAo(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentKernel.xy;
    if(any(id.xy>=size)||any(size==0u)||any(size>4096u)||size.x*size.y>262144u)return;
    uint w,h;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    UnoccludedAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    HorizonFactor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 original=Original.Load(int3(id.xy,0));uint4 raw=asuint(original);
    Composite[id.xy]=asfloat(raw);HorizonFactor[id.xy]=float4(1,0,0,0);
    if(!sourceValid(original)||!controlsValid())return;
    float d=DeviceDepth.Load(int3(id.xy,0));
    float4 normal=WorldNormal.Load(int3(id.xy,0)),ambient=UnoccludedAmbient.Load(int3(id.xy,0));
    if(!depthQualified(d)||!normalQualified(normal)||!ambientValid(ambient,raw.rgb))return;
    precise float3 receiver=reconstruct(id.xy,size,d,Projection);
    precise float n2=dotOrdered(normal.xyz,normal.xyz);
    precise float3 N=normal.xyz/sqrt(n2);
    if(!all(isfinite(receiver))||receiver.z<Projection.x||receiver.z>=Projection.y||dotOrdered(N,receiver)>=-.001f)return;
    // Explicit stable orthonormal basis at the current receiver, with true
    // tangent azimuth derived from each reconstructed metric displacement.
    float3 absN=abs(N);
    // Least-aligned reference, deterministic x/y/z tie order.
    float3 axis=absN.x<=absN.y&&absN.x<=absN.z?float3(1,0,0):
                (absN.y<=absN.z?float3(0,1,0):float3(0,0,1));
    precise float3 U=cross(axis,N);U/=sqrt(dotOrdered(U,U));
    precise float3 V=cross(N,U);V/=sqrt(dotOrdered(V,V));
    if(!all(isfinite(U))||!all(isfinite(V)))return;
    precise float2 footprint=(Metric.x*float2(size))/(2.f*Projection.zw*receiver.z);
    float4 first=0.f,second=0.f;uint positiveTaps=0u;
    [loop] for(uint dir=0u;dir<8u;++dir)
    {
        [loop] for(uint ring=1u;ring<=4u;++ring)
        {
            precise float fraction=float(ring)/5.f;
            precise float2 offsetf=(footprint*Dir[dir])*fraction;
            int2 offset=int2(round(offsetf));if(all(offset==0))continue;
            int2 q=int2(id.xy)+offset;if(any(q<0)||any(q>=int2(size)))continue;
            float sampleDepth=DeviceDepth.Load(int3(q,0));float4 sampleNormal=WorldNormal.Load(int3(q,0));
            if(!depthQualified(sampleDepth)||!normalQualified(sampleNormal))continue;
            precise float3 p=reconstruct(uint2(q),size,sampleDepth,Projection);
            precise float3 delta=p-receiver;
            precise float len2=dotOrdered(delta,delta);
            if(!rawFinite(len2)||len2<=1e-8f||len2>=Metric.x*Metric.x||abs(delta.z)>Metric.x*.75f)continue;
            precise float len=sqrt(len2);
            precise float elevation=dotOrdered(N,delta)/len;
            if(!rawFinite(elevation)||elevation<=Metric.y)continue;
            precise float u=dotOrdered(U,delta),v=dotOrdered(V,delta);
            precise float tangent2=u*u+v*v;
            if(!rawFinite(tangent2)||tangent2<=len2*1e-8f)continue;
            precise float tangentLength=sqrt(tangent2);
            u/=tangentLength;v/=tangentLength;
            if(!rawFinite(u)||!rawFinite(v))continue;
            precise float angular=saturate((elevation-Metric.y)/(1.f-Metric.y));
            precise float radial=saturate(1.f-len/Metric.x);
            precise float score=(angular*angular)*(radial*radial);
            if(!rawFinite(score)||score<MinNormal)continue;
            positiveTaps++;
            // Nearest of eight equal angular directions, strict comparison
            // keeps the lowest index on a tie. Explicit scalar updates avoid
            // dynamic vector lvalues and repeated candidate contributions.
            float best=u;uint sector=0u;
            precise float dot1=Diagonal*(u+v);
            precise float dot3=Diagonal*(-u+v);
            precise float dot5=Diagonal*(-u-v);
            precise float dot7=Diagonal*(u-v);
            if(dot1>best){best=dot1;sector=1u;}
            if(v>best){best=v;sector=2u;}
            if(dot3>best){best=dot3;sector=3u;}
            if(-u>best){best=-u;sector=4u;}
            if(dot5>best){best=dot5;sector=5u;}
            if(-v>best){best=-v;sector=6u;}
            if(dot7>best){sector=7u;}
            if(sector==0u)first.x=max(first.x,score);
            else if(sector==1u)first.y=max(first.y,score);
            else if(sector==2u)first.z=max(first.z,score);
            else if(sector==3u)first.w=max(first.w,score);
            else if(sector==4u)second.x=max(second.x,score);
            else if(sector==5u)second.y=max(second.y,score);
            else if(sector==6u)second.z=max(second.z,score);
            else second.w=max(second.w,score);
        }
    }
    precise float sum=((first.x+first.y)+(first.z+first.w))+((second.x+second.y)+(second.z+second.w));
    uint sectors=(uint)(first.x>0.f)+(uint)(first.y>0.f)+(uint)(first.z>0.f)+(uint)(first.w>0.f)
                +(uint)(second.x>0.f)+(uint)(second.y>0.f)+(uint)(second.z>0.f)+(uint)(second.w>0.f);
    precise float visibility=clamp(1.f-.65f*Metric.z*(sum*.125f),MinVisibility,1.f);
    HorizonFactor[id.xy]=float4(visibility,float(positiveTaps),float(sectors),1.f);
    if(rawOne(visibility))return;
    Composite[id.xy]=asfloat(uint4(
        occludedLane(raw.x,ambient.x,visibility),
        occludedLane(raw.y,ambient.y,visibility),
        occludedLane(raw.z,ambient.z,visibility),
        raw.w));
}
