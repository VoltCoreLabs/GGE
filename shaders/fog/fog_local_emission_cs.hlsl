// Original GGE, MIT. Explicit current-only local emissive participating medium.
// No inferred external light, game/weather source, point-light occlusion or history.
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
    float4 EmitterCenterRadius; // actual owned fixed-axis world metres
    float4 EmitterRadiance;     // bounded effective local medium RGB source, reserved zero
};
Texture2D<float4> OldFogColor : register(t0);
Texture2D<float4> OldOptical : register(t1);
Texture2D<float4> OldSamples : register(t2);
RWTexture2D<float4> LocalFogColor : register(u0);
RWTexture2D<float4> LocalDiagnostic : register(u1); // actual segments, entry, exit, front coverage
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

bool localValid()
{
    return all(isfinite(EmitterCenterRadius))&&all(abs(EmitterCenterRadius.xyz)<=1024.f)
        &&EmitterCenterRadius.w>=.25f&&EmitterCenterRadius.w<=128.f
        &&lightValid(EmitterRadiance,16.f)&&any(EmitterRadiance.rgb>0.f);
}
// Analytic Beer-Lambert optical depth of the existing clamped exponential
// height field. Use the denser endpoint and positive slope magnitude,
// including an exact split at the base plane; never exponentiate +height.
float phi(float x)
{
    if(x<.001f)return 1.f-x*(.5f-x*(1.f/6.f));
    return (1.f-exp(-x))/x;
}
float opticalDepth(float a,float b,float3 ray)
{
    float span=b-a;if(span<=0.f)return 0.f;
    float h0=(CameraDistance.y-Medium.z)+ray.y*a;
    float h1=(CameraDistance.y-Medium.z)+ray.y*b;
    float lo=min(h0,h1),hi=max(h0,h1);
    if(rawZero(Medium.y)||hi<=0.f)return Medium.x*span;
    float above=span;
    if(lo<0.f)above=span*(hi/(hi-lo));
    float denseHeight=max(lo,0.f);
    float slope=Medium.y*abs(ray.y)*above;
    float integrated=(span-above)+above*exp(-Medium.y*denseHeight)*phi(slope);
    return Medium.x*clamp(integrated,0.f,span);
}
float stableOpacity(float tau)
{
    return tau<.001f?tau*(1.f-tau*(.5f-tau*(1.f/6.f))):1.f-exp(-tau);
}
bool interval(float3 ray,float farDistance,out float entry,out float exit)
{
    float3 delta=EmitterCenterRadius.xyz-CameraDistance.xyz;
    float along=dot(delta,ray);
    float3 perpendicular=delta-ray*along;
    float d2=dot(perpendicular,perpendicular);
    float r2=EmitterCenterRadius.w*EmitterCenterRadius.w;
    entry=0.f;exit=0.f;
    // A tangent or a sphere wholly outside actual forward visible depth
    // has no positive interval, and does not manufacture any local work.
    if(d2>=r2)return false;
    float chord=sqrt(r2-d2);
    entry=max(0.f,along-chord);
    exit=min(farDistance,along+chord);
    return exit>entry;
}
struct Integrated{float T;float3 S;};
void integrate(inout Integrated x,float a,float b,float3 ray,inout uint samples)
{
    if(b<=a)return;
    ++samples;
    float tau=opticalDepth(a,b,ray);
    float mid=.5f*(a+b);
    float3 offset=(CameraDistance.xyz+ray*mid)-EmitterCenterRadius.xyz;
    float edge=saturate(1.f-dot(offset,offset)/(EmitterCenterRadius.w*EmitterCenterRadius.w));
    float radial=edge*edge*(3.f-2.f*edge);
    float weight=x.T*stableOpacity(tau)*radial;
    x.S+=EmitterRadiance.rgb*weight;
    x.T*=exp(-tau);
}
[numthreads(8,8,1)]
void CSFogLocalEmission(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    OldFogColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldOptical.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldSamples.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LocalFogColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LocalDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 old=OldFogColor.Load(int3(id.xy,0)),o=OldOptical.Load(int3(id.xy,0)),s=OldSamples.Load(int3(id.xy,0));
    // The closed graph guarantees these actual outputs from the exact old
    // same-current native fog writer. No local support means raw old color.
    LocalFogColor[id.xy]=old;LocalDiagnostic[id.xy]=0.f;
    if(!baseValid(old)||!controlsValid()||!localValid())return;
    if(!all(isfinite(o))||!all(isfinite(s))||!rawNN4(o)||!rawNN4(s)
        ||!rawOne(s.z)||!rawZero(s.w)||s.y>1.f||!normalOrZero1(s.y)
        ||s.x<float(ExtentSteps.z)||s.x>float(ExtentSteps.z+1u)
        ||o.x<=0.f||o.x>CameraDistance.w||o.y>o.x||o.z>1.f||o.w>1.f||o.w<o.z)return;
    float coverage=s.y;
    if(rawZero(coverage)?(!rawZero(o.y)||!rawOne(o.w)):o.y<=0.f)return;
    precise float2 uv=(float2(id.xy)+.5f)/float2(size);
    precise float x=(uv.x*2.f-1.f)*Projection.z;
    precise float y=(uv.y*(-2.f)+1.f)*Projection.w;
    precise float xy=x*x+y*y;
    precise float lengthRay=sqrt(xy+1.f);
    precise float3 ray=float3(x,y,1.f)/lengthRay;
    float entry,exit;
    float visibleFar=rawOne(coverage)?o.y:o.x;
    if(!interval(ray,visibleFar,entry,exit))return;
    // Attenuate from the actual current camera through the medium to the
    // emitter; no inferred transmission through a scene occluder. Then only
    // integrate local source inside the clipped visible interval.
    Integrated acc;acc.T=exp(-opticalDepth(0.f,entry,ray));acc.S=0.f;
    float3 front=0.f;bool captured=rawZero(coverage)||o.y<=entry;
    uint samples=0u;
    precise float step=(exit-entry)/16.f;
    [loop] for(uint k=0u;k<16u;++k)
    {
        precise float a=entry+float(k)*step;
        precise float b=(k==15u)?exit:entry+float(k+1u)*step;
        if(!captured&&o.y<=b)
        {
            integrate(acc,a,o.y,ray,samples);front=acc.S;captured=true;
            integrate(acc,o.y,b,ray,samples);
        }
        else integrate(acc,a,b,ray,samples);
    }
    if(!captured)front=acc.S;
    // Known explicitly authored front coverage; no local light through the
    // opaque endpoint, and full front coverage never receives light behind it.
    float3 added=rawZero(coverage)?acc.S:(rawOne(coverage)?front:acc.S+(front-acc.S)*coverage);
    added=clamp(added,0.f,EmitterRadiance.rgb);
    if(any(added>0.f))
    {
        float3 rgb=old.rgb;
        [unroll] for(uint j=0u;j<3u;++j)
        {
            if(added[j]>0.f)rgb[j]=min(old[j]+added[j],64.f);
        }
        LocalFogColor[id.xy]=float4(rgb,asfloat(asuint(old.a)));
    }
    LocalDiagnostic[id.xy]=float4(float(samples),entry,exit,coverage);
}
