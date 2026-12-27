// Original GGE, MIT. Separate explicit owned wave/detail and foam coverage,
// native geometric surface and opaque background. No inferred water or sky.
cbuffer WaterWetness : register(b0)
{
    float4 Projection;
    float4 Optics; // metric range, residual thickness, water strength, wetness
    float4 Absorption;
    float4 SunDirection;
    float4 SunRadiance;
    uint4 ExtentSteps;
};
Texture2D<float4> Original : register(t0);
Texture2D<float> SurfaceDepth : register(t1);
Texture2D<float4> SurfaceNormal : register(t2);
Texture2D<float4> OwnedMaterial : register(t3);
Texture2D<float4> OwnedDiffuse : register(t4);
Texture2D<float> BackgroundDepth : register(t5);
Texture2D<float4> BackgroundNormal : register(t6);
Texture2D<float4> BackgroundColor : register(t7);
Texture2D<float4> OwnedDetailFoam : register(t8);
RWTexture2D<float4> WaterColor : register(u0);
RWTexture2D<float4> ReflectionHit : register(u1);
RWTexture2D<float4> TransmissionHit : register(u2);
RWTexture2D<float4> Diagnostic : register(u3);
static const float MinPositiveNormal=1.17549435e-38f;
static const float Eta=1.f/1.333f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool rawTwo(float x){return asuint(x)==0x40000000u;}
bool rawThree(float x){return asuint(x)==0x40400000u;}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool normalOrZero1(float x){uint b=asuint(x)&0x7fffffffu;return b==0u||b>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
float orderedDot(float3 a,float3 b){precise float x=a.x*b.x;precise float y=a.y*b.y;precise float z=a.z*b.z;precise float xy=x+y;precise float d=xy+z;return d;}
bool unitValid(float3 n){precise float delta=orderedDot(n,n)-1.f;return all(isfinite(n))&&all(abs(n)<=1.f)&&abs(delta)<=1e-4f;}
bool normalValid(float4 n){return rawOne(n.w)&&unitValid(n.xyz);}
bool depthValid(float d){return isfinite(d)&&rawNN1(d)&&d<1.f;}
bool lightValid(float4 l,float cap){return all(isfinite(l))&&rawNN4(l)&&all(l.rgb<=cap)&&normalOrZero3(l.rgb)&&rawZero(l.w);}
bool controlsValid()
{
    return all(isfinite(Projection))&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&Projection.y<=1024.f
      &&Projection.y/Projection.x<=4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)
      &&all(isfinite(Optics))&&rawNN4(Optics)&&Optics.x>=1.f&&Optics.x<=16.f&&Optics.y>=.025f&&Optics.y<=.5f&&all(Optics.zw<=1.f)&&normalOrZero1(Optics.z)&&normalOrZero1(Optics.w)
      &&lightValid(Absorption,2.f)&&unitValid(SunDirection.xyz)&&rawZero(SunDirection.w)&&lightValid(SunRadiance,16.f)
      &&(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)&&ExtentSteps.w==5u;
}
float metricZ(float d){precise float r=Projection.x/Projection.y;precise float q=1.f-r;precise float v=d*q;precise float z=Projection.x/(1.f-v);return z;}
float3 pointAt(uint2 ip,float z)
{
    precise float2 uv=(float2(ip)+.5f)/float2(ExtentSteps.xy);
    precise float2 ndc=uv*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float2 xy=ndc*Projection.zw*z;
    return float3(xy,z);
}
bool projectPoint(float3 p,out uint2 ip)
{
    ip=0u;if(!all(isfinite(p))||p.z<Projection.x||p.z>=Projection.y)return false;
    precise float2 q=p.xy/(p.z*Projection.zw)*float2(.5f,-.5f)+.5f;
    if(any(q<0.f)||any(q>=1.f)||!all(isfinite(q)))return false;
    precise float2 texel=q*float2(ExtentSteps.xy);
    ip=uint2(texel);return all(ip<ExtentSteps.xy);
}
bool raySample(float3 origin,float3 direction,float t,out uint2 ip,out float delta,out float z,inout uint samples)
{
    ++samples;ip=0u;delta=0.f;z=0.f;
    precise float3 p=origin+direction*t;
    if(!projectPoint(p,ip))return false;
    float d=BackgroundDepth.Load(int3(ip,0));if(!depthValid(d))return false;
    z=metricZ(d);precise float dlt=p.z-z;delta=dlt;return isfinite(delta)&&isfinite(z);
}
bool trace(float3 origin,float3 direction,out float4 hit,out float3 radiance,inout uint samples)
{
    hit=0.f;radiance=0.f;
    uint2 ip;float last,z;
    if(!raySample(origin,direction,0.f,ip,last,z,samples)||last>=0.f)return false;
    precise float step=Optics.x/float(ExtentSteps.z);float previous=0.f;
    [loop] for(uint j=1u;j<=ExtentSteps.z;++j)
    {
        precise float t=float(j)*step;float delta;
        if(!raySample(origin,direction,t,ip,delta,z,samples))return false;
        if(last<0.f&&delta>=0.f)
        {
            float lo=previous,hi=t;
            [unroll] for(uint refine=0u;refine<5u;++refine)
            {
                precise float mid=(lo+hi)*.5f;
                if(!raySample(origin,direction,mid,ip,delta,z,samples))return false;
                if(delta>=0.f)hi=mid;else lo=mid;
            }
            if(!raySample(origin,direction,hi,ip,delta,z,samples))return false;
            float4 n=BackgroundNormal.Load(int3(ip,0)),c=BackgroundColor.Load(int3(ip,0));
            if(hi<.12f||delta>Optics.y||!normalValid(n)||orderedDot(n.xyz,direction)>=-.05f||!baseValid(c))return false;
            hit=float4(float2(ip),z,hi);radiance=c.rgb;return true;
        }
        last=delta;previous=t;
    }
    return false;
}
[numthreads(8,8,1)]
void CSWaterDetailFoam(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDiffuse.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDetailFoam.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WaterColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReflectionHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    TransmissionHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 base=Original.Load(int3(id.xy,0));uint4 raw=asuint(base);
    WaterColor[id.xy]=baseValid(base)?asfloat(raw):0.f;ReflectionHit[id.xy]=0.f;TransmissionHit[id.xy]=0.f;Diagnostic[id.xy]=0.f;
    if(!baseValid(base)||!controlsValid())return;
    float4 m=OwnedMaterial.Load(int3(id.xy,0)),n=SurfaceNormal.Load(int3(id.xy,0));
    float d=SurfaceDepth.Load(int3(id.xy,0)),bd=BackgroundDepth.Load(int3(id.xy,0));
    if(!rawOne(m.w)||(!rawTwo(m.x)&&!rawThree(m.x))||!depthValid(d)||!normalValid(n))return;
    precise float3 p=pointAt(id.xy,metricZ(d));precise float3 incident=p/sqrt(orderedDot(p,p));
    precise float facing=max(orderedDot(n.xyz,incident),-1.f);if(facing>=-.05f)return;
    float4 diffuse=OwnedDiffuse.Load(int3(id.xy,0));
    float4 detail=OwnedDetailFoam.Load(int3(id.xy,0));
    bool authored=!zero4(detail);
    // Wet/dry land cannot acquire a water normal or foam by inference.
    if(authored&&!rawThree(m.x))return;
    if(rawTwo(m.x))
    {
        if(rawZero(Optics.w)||!isfinite(m.y)||!rawNN1(m.y)||!normalOrZero1(m.y)||rawZero(m.y)||m.y>1.f||!isfinite(m.z)||m.z<.1f||m.z>1.f
          ||!depthValid(bd)||asuint(d)!=asuint(bd)||any(asuint(n)!=asuint(BackgroundNormal.Load(int3(id.xy,0))))||any(raw!=asuint(BackgroundColor.Load(int3(id.xy,0))))
          ||!baseValid(diffuse)||!rawZero(diffuse.w)||!normalOrZero3(diffuse.rgb)||any((asuint(diffuse.rgb)&0x7fffffffu)>(raw.rgb&0x7fffffffu)))return;
        precise float a=Optics.w*m.y;if(a<MinPositiveNormal)return;
        float nl=max(orderedDot(n.xyz,SunDirection.xyz),0.f);
        float3 v=SunDirection.xyz-incident;float lengthV=sqrt(orderedDot(v,v));
        float nh=lengthV>1e-6f?saturate(orderedDot(n.xyz,v/lengthV)):0.f;
        float exponent=8.f+120.f*(1.f-m.z);float spec=.04f*a*nl*pow(abs(nh),exponent);
        uint4 result=raw;
        [unroll] for(uint k=0u;k<3u;++k){precise float change=-.35f*a*diffuse[k]+spec*SunRadiance[k];if(abs(change)>=MinPositiveNormal)result[k]=asuint(clamp(asfloat(raw[k])+change,0.f,64.f));}
        WaterColor[id.xy]=asfloat(result);Diagnostic[id.xy]=float4(2.f,a,0.f,1.f);return;
    }
    if(rawZero(Optics.z)||!rawZero(m.y)||!rawZero(m.z)||!zero4(diffuse)||!depthValid(bd)||(asuint(d)&0x7fffffffu)>=(asuint(bd)&0x7fffffffu))return;
    precise float3 reflected=incident-n.xyz*(2.f*facing);
    precise float k=1.f-Eta*Eta*(1.f-facing*facing);if(k<=0.f)return;
    precise float3 transmitted=Eta*incident-(Eta*facing+sqrt(k))*n.xyz;
    if(authored)
    {
        if(!unitValid(detail.xyz)||!normalOrZero3(detail.xyz)||
           !isfinite(detail.w)||!rawNN1(detail.w)||!normalOrZero1(detail.w)||detail.w>1.f||
           orderedDot(n.xyz,detail.xyz)<.94f)return;
        // The known native front/back positions are not a shoreline classifier.
        // They are a local geometric clearance guard on explicit owner foam.
        if(!rawZero(detail.w))
        {
            precise float3 back=pointAt(id.xy,metricZ(bd));
            float separation=-orderedDot(n.xyz,back-p);
            if(separation<.02f||separation>.45f)return;
        }
        facing=max(orderedDot(detail.xyz,incident),-1.f);if(facing>=-.05f)return;
        reflected=incident-detail.xyz*(2.f*facing);
        k=1.f-Eta*Eta*(1.f-facing*facing);if(k<=0.f)return;
        transmitted=Eta*incident-(Eta*facing+sqrt(k))*detail.xyz;
        if(orderedDot(reflected,n.xyz)<=.05f||orderedDot(transmitted,n.xyz)>=-.05f)return;
    }
    // Preserve the actual geometric plane offsets, never offset by an optical
    // normal or trace an invented displaced surface.
    uint samples=0u;float4 rr,tr;float3 rc,tc;
    bool rh=trace(p+n.xyz*.06f,reflected,rr,rc,samples);
    bool th=trace(p-n.xyz*.06f,transmitted,tr,tc,samples);
    if(!rh||!th)return;
    float f0=(1.f-Eta)/(1.f+Eta);f0*=f0;
    float f=1.f+facing;float f2=f*f;float fresnel=f0+(1.f-f0)*f2*f2*f;
    float3 target=rc*fresnel+tc*(1.f-fresnel)*exp(-Absorption.rgb*tr.w);
    if(authored&&!rawZero(detail.w))
    {
        // Coverage replaces, rather than adds to, the underlying optical
        // energy. Fixed achromatic diffuse foam uses the actual known sun only.
        float foamDiffuse=.78f/3.14159265358979323846f*max(orderedDot(detail.xyz,SunDirection.xyz),0.f);
        target=target*(1.f-detail.w)+detail.w*foamDiffuse*SunRadiance.rgb;
    }
    float3 result=base.rgb+(target-base.rgb)*Optics.z;
    WaterColor[id.xy]=float4(clamp(result,0.f,64.f),asfloat(raw.a));
    ReflectionHit[id.xy]=rr;TransmissionHit[id.xy]=tr;Diagnostic[id.xy]=float4(3.f,fresnel,float(samples),1.f);
}
