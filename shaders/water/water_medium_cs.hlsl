// Original GGE, MIT. Current owned single-scattering proxy using the actual
// unchanged detail/foam v2 result and its native visible dual-hit receipts.
cbuffer WaterMedium : register(b0)
{
    float4 Projection;
    float4 Optics;
    float4 Absorption;
    float4 SunDirection;
    float4 SunRadiance;
    uint4 ExtentSteps;
    float4 Scattering;
    float4 MediumSource;
};
Texture2D<float4> BaselineColor : register(t0);
Texture2D<float4> BaselineReflection : register(t1);
Texture2D<float4> BaselineTransmission : register(t2);
Texture2D<float4> BaselineDiagnostic : register(t3);
Texture2D<float4> Original : register(t4);
Texture2D<float> BackgroundDepth : register(t5);
Texture2D<float4> BackgroundColor : register(t6);
Texture2D<float4> OwnedDetailFoam : register(t7);
Texture2D<float4> OwnedMaterial : register(t8);
RWTexture2D<float4> WaterColor : register(u0);
RWTexture2D<float4> ReflectionHit : register(u1);
RWTexture2D<float4> TransmissionHit : register(u2);
RWTexture2D<float4> Diagnostic : register(u3);
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool rawThree(float x){return asuint(x)==0x40400000u;}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool normalOrZero1(float x){uint b=asuint(x)&0x7fffffffu;return b==0u||b>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
float orderedDot(float3 a,float3 b){precise float x=a.x*b.x;precise float y=a.y*b.y;precise float z=a.z*b.z;precise float xy=x+y;precise float d=xy+z;return d;}
bool unitValid(float3 n){precise float delta=orderedDot(n,n)-1.f;return all(isfinite(n))&&all(abs(n)<=1.f)&&abs(delta)<=1e-4f;}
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
bool currentHit(float4 hit, out float3 radiance)
{
    radiance=0.f;
    if(!all(isfinite(hit))||!rawNN4(hit)||any(hit.xy>=float2(ExtentSteps.xy))||
       any(hit.xy!=floor(hit.xy))||hit.z<Projection.x||hit.z>=Projection.y||
       hit.w<.12f||hit.w>Optics.x+.0001f)return false;
    uint2 coord=uint2(hit.xy);
    float d=BackgroundDepth.Load(int3(coord,0));
    if(!depthValid(d))return false;
    float z=metricZ(d);
    if(!isfinite(z)||abs(z-hit.z)>max(.0001f,.0001f*z))return false;
    float4 c=BackgroundColor.Load(int3(coord,0));
    if(!baseValid(c))return false;
    radiance=c.rgb;return true;
}
float stableOpacity(float tau)
{
    if(tau<.001f)return tau*(1.f-tau*(.5f-tau/6.f));
    return 1.f-exp(-tau);
}
uint mediumLane(uint raw,float scattering,float absorption,float mediumSource,float reflected,float transmitted,
                float base,float fresnel,float cov,float foam,float sun,float distance)
{
    if(rawZero(scattering))return raw;
    float sigma=absorption+scattering;
    float tau=sigma*distance;
    float lit=transmitted*exp(-tau)+mediumSource*(scattering/sigma)*stableOpacity(tau);
    float oldLit=transmitted*exp(-absorption*distance);
    if(lit==oldLit)return raw;
    float target=reflected*fresnel+lit*(1.f-fresnel);
    if(!rawZero(cov))target=target*(1.f-cov)+cov*foam*sun;
    float color=clamp(base+(target-base)*Optics.z,0.f,64.f);
    // No effective source: independently rounded active arithmetic must
    // never brighten the actual old native result.
    if(rawZero(mediumSource))color=min(color,asfloat(raw));
    return isfinite(color)?asuint(color):raw;
}
[numthreads(8,8,1)]
void CSWaterMedium(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    BaselineColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BaselineReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BaselineTransmission.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BaselineDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BackgroundColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDetailFoam.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WaterColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReflectionHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    TransmissionHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 old=BaselineColor.Load(int3(id.xy,0)),rr=BaselineReflection.Load(int3(id.xy,0));
    float4 tr=BaselineTransmission.Load(int3(id.xy,0)),diag=BaselineDiagnostic.Load(int3(id.xy,0));
    uint4 raw=asuint(old);
    WaterColor[id.xy]=asfloat(raw);ReflectionHit[id.xy]=asfloat(asuint(rr));
    TransmissionHit[id.xy]=asfloat(asuint(tr));Diagnostic[id.xy]=asfloat(asuint(diag));
    if(!controlsValid()||!lightValid(Scattering,2.f)||!lightValid(MediumSource,16.f)||
       zero4(Scattering)||rawZero(Optics.z)||!baseValid(old))return;
    float4 m=OwnedMaterial.Load(int3(id.xy,0)),base=Original.Load(int3(id.xy,0));
    if(!baseValid(base)||asuint(base.a)!=raw.a||!rawThree(m.x)||!rawOne(m.w)||
       !rawZero(m.y)||!rawZero(m.z)||!rawThree(diag.x)||!rawOne(diag.w)||
       !isfinite(diag.y)||!rawNN1(diag.y)||diag.y>1.f||
       !isfinite(diag.z)||diag.z<=0.f||diag.z>2.f*(float(ExtentSteps.z)+7.f)||
       diag.z!=floor(diag.z))return;
    float4 detail=OwnedDetailFoam.Load(int3(id.xy,0));
    bool authored=!zero4(detail);
    if(authored&&(!unitValid(detail.xyz)||!normalOrZero3(detail.xyz)||
       !isfinite(detail.w)||!rawNN1(detail.w)||!normalOrZero1(detail.w)||detail.w>1.f))return;
    if(rawOne(detail.w))return;
    float3 rc,tc;
    if(!currentHit(rr,rc)||!currentHit(tr,tc))return;
    float fresnel=diag.y;
    float cov=authored?detail.w:0.f;
    float foam=0.f;
    if(!rawZero(cov))foam=.78f/3.14159265358979323846f*max(orderedDot(detail.xyz,SunDirection.xyz),0.f);
    uint4 result=uint4(
        mediumLane(raw.x,Scattering.x,Absorption.x,MediumSource.x,rc.x,tc.x,base.x,fresnel,cov,foam,SunRadiance.x,tr.w),
        mediumLane(raw.y,Scattering.y,Absorption.y,MediumSource.y,rc.y,tc.y,base.y,fresnel,cov,foam,SunRadiance.y,tr.w),
        mediumLane(raw.z,Scattering.z,Absorption.z,MediumSource.z,rc.z,tc.z,base.z,fresnel,cov,foam,SunRadiance.z,tr.w),
        raw.w);
    WaterColor[id.xy]=asfloat(result);
}
