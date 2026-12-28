// Original GGE, MIT. Explicit current authored local spotlight absent from
// the existing material base. No inferred source or shadow caster.
cbuffer MaterialSpotlight : register(b0)
{
    float4 Projection;
    float4 ToLightStrength;
    float4 DirectRadiance;
    float4 AmbientIrradiance;
    uint4 ExtentReserved;
    float4 PositionRange;
    float4 ForwardOuter;
    float4 IntensityInner;
};
Texture2D<float4> BaselineColor : register(t0);
Texture2D<float4> BaselineDirect : register(t1);
Texture2D<float4> BaselineAmbient : register(t2);
Texture2D<float4> BaselineDiagnostic : register(t3);
Texture2D<float4> Original : register(t4);
Texture2D<float> DeviceDepth : register(t5);
Texture2D<float4> WorldNormal : register(t6);
Texture2D<float4> OwnedMaterial : register(t7);
Texture2D<float4> OwnedAlbedo : register(t8);
Texture2D<float4> OwnedSkinProfile : register(t9);
Texture2D<float4> OwnedSpotlightVisibility : register(t10);
RWTexture2D<float4> MaterialColor : register(u0);
RWTexture2D<float4> DirectTarget : register(u1);
RWTexture2D<float4> AmbientTarget : register(u2);
RWTexture2D<float4> Diagnostic : register(u3);
static const float MinPositiveNormal=1.17549435e-38f;
static const float Pi=3.14159265358979323846f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool rawTwo(float x){return asuint(x)==0x40000000u;}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool normalOrZero1(float x){uint b=asuint(x)&0x7fffffffu;return b==0u||b>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
float orderedDot(float3 a,float3 b){precise float x=a.x*b.x;precise float y=a.y*b.y;precise float z=a.z*b.z;precise float xy=x+y;precise float d=xy+z;return d;}
bool unitValid(float3 n){precise float delta=orderedDot(n,n)-1.f;return all(isfinite(n))&&all(abs(n)<=1.f)&&abs(delta)<=1e-4f;}
bool normalValid(float4 n){return rawOne(n.w)&&unitValid(n.xyz);}
bool depthValid(float d){return isfinite(d)&&rawNN1(d)&&d<1.f;}
bool componentValid(float4 c,float cap){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=cap)&&normalOrZero3(c.rgb)&&rawZero(c.w);}
bool controlsValid()
{
    return all(isfinite(Projection))&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&Projection.y<=1024.f
      &&Projection.y/Projection.x<=4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)
      &&unitValid(ToLightStrength.xyz)&&isfinite(ToLightStrength.w)&&ToLightStrength.w>=MinPositiveNormal&&ToLightStrength.w<=1.f
      &&componentValid(DirectRadiance,8.f)&&componentValid(AmbientIrradiance,4.f)&&all(ExtentReserved.zw==0u);
}
uint materialClass(float4 m,float4 skin)
{
    if(!rawOne(m.w)||!isfinite(m.y)||m.y<.2f||m.y>1.f)return 0u;
    if(rawOne(m.x)&&rawZero(m.z)&&zero4(skin))return 1u;
    if(rawTwo(m.x)&&rawOne(m.z)&&zero4(skin))return 2u;
    return 0u;
}
float metricZ(float d){precise float r=Projection.x/Projection.y;precise float q=1.f-r;precise float v=d*q;precise float z=Projection.x/(1.f-v);return z;}
float3 viewAt(uint2 ip,float z)
{
    precise float2 uv=(float2(ip)+.5f)/float2(ExtentReserved.xy);
    precise float2 ndc=uv*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float2 xy=-ndc*Projection.zw*z;
    precise float3 v=float3(xy,-z);
    precise float3 result=v/sqrt(orderedDot(v,v));return result;
}
float smith(float x,float a2){return 2.f*x/(x+sqrt(a2+(1.f-a2)*x*x));}
float pow5(float x){float x2=x*x;return x2*x2*x;}
float3 pointAt(uint2 ip,float z)
{
    precise float2 uv=(float2(ip)+.5f)/float2(ExtentReserved.xy);
    precise float2 ndc=uv*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float2 xy=ndc*Projection.zw*z;
    return float3(xy,z);
}
bool spotValid()
{
    return all(isfinite(PositionRange))&&all(abs(PositionRange.xyz)<=1024.f)&&PositionRange.w>=1.f&&PositionRange.w<=64.f
        &&unitValid(ForwardOuter.xyz)&&isfinite(ForwardOuter.w)&&ForwardOuter.w>=.5f&&ForwardOuter.w<=.98f
        &&all(isfinite(IntensityInner))&&rawNN1(IntensityInner.x)&&rawNN1(IntensityInner.y)&&rawNN1(IntensityInner.z)
        &&normalOrZero3(IntensityInner.rgb)&&all(IntensityInner.rgb<=8.f)&&any(IntensityInner.rgb>0.f)
        &&IntensityInner.w>=ForwardOuter.w+.01f&&IntensityInner.w<=.9999f;
}
bool actualTarget(float4 c)
{
    return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&rawZero(c.w);
}
bool visibilityValid(float4 c)
{
    return isfinite(c.x)&&rawNN1(c.x)&&normalOrZero1(c.x)&&c.x<=1.f
        &&rawZero(c.y)&&rawZero(c.z)&&rawOne(c.w);
}
float cubic(float t){return saturate(t*t*(3.f-2.f*t));}
struct Lane {uint color;uint direct;};
Lane compose(uint color,uint direct,float addition)
{
    Lane result;result.color=color;result.direct=direct;
    if(!isfinite(addition)||addition<MinPositiveNormal)return result;
    precise float next=min(asfloat(direct)+addition,64.f);
    precise float delta=next-asfloat(direct);
    if(!isfinite(next)||!isfinite(delta)||delta<=0.f)return result;
    result.direct=asuint(next);
    precise float newColor=min(asfloat(color)+ToLightStrength.w*delta,64.f);
    if(isfinite(newColor)&&newColor>asfloat(color))result.color=asuint(newColor);
    return result;
}
[numthreads(8,8,1)]
void CSMaterialSpotlight(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentReserved.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    BaselineColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BaselineDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BaselineAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    BaselineDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedSkinProfile.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedSpotlightVisibility.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    MaterialColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DirectTarget.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    AmbientTarget.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 old=BaselineColor.Load(int3(id.xy,0)),direct=BaselineDirect.Load(int3(id.xy,0));
    float4 ambient=BaselineAmbient.Load(int3(id.xy,0)),diag=BaselineDiagnostic.Load(int3(id.xy,0));
    uint4 raw=asuint(old),rawD=asuint(direct);
    MaterialColor[id.xy]=asfloat(raw); DirectTarget[id.xy]=asfloat(rawD);
    AmbientTarget[id.xy]=asfloat(asuint(ambient)); Diagnostic[id.xy]=asfloat(asuint(diag));
    if(!controlsValid()||!spotValid()||!baseValid(old)||!actualTarget(direct)||!actualTarget(ambient)
        ||(!rawOne(diag.x)&&!rawTwo(diag.x))||!rawOne(diag.w)||!isfinite(diag.y)||abs(diag.y)>1.f
        ||!isfinite(diag.z)||diag.z<.05f||diag.z>1.f)return;
    float4 original=Original.Load(int3(id.xy,0)),m=OwnedMaterial.Load(int3(id.xy,0));
    float4 skin=OwnedSkinProfile.Load(int3(id.xy,0)),n=WorldNormal.Load(int3(id.xy,0));
    float4 albedo=OwnedAlbedo.Load(int3(id.xy,0)),vis=OwnedSpotlightVisibility.Load(int3(id.xy,0));
    float depth=DeviceDepth.Load(int3(id.xy,0));
    if(!baseValid(original)||asuint(original.a)!=raw.a||materialClass(m,skin)!=uint(diag.x)
        ||!normalValid(n)||!componentValid(albedo,1.f)||!depthValid(depth)
        ||!visibilityValid(vis)||rawZero(vis.x))return;
    float z=metricZ(depth);
    if(!isfinite(z)||z<Projection.x||z>=Projection.y)return;
    precise float3 v=viewAt(id.xy,z);
    precise float nv=min(orderedDot(n.xyz,v),1.f);
    float oldNL=clamp(orderedDot(n.xyz,ToLightStrength.xyz),-1.f,1.f);
    if(nv<.05f||abs(nv-diag.z)>.0001f||abs(oldNL-diag.y)>.0001f)return;
    precise float3 q=pointAt(id.xy,z)-PositionRange.xyz;
    precise float d2=orderedDot(q,q);
    precise float range2=PositionRange.w*PositionRange.w;
    if(!isfinite(d2)||d2<=.0625f||d2>=range2)return;
    float distance=sqrt(d2);
    precise float3 L=-q/distance;
    float nl=min(orderedDot(n.xyz,L),1.f);
    float mu=orderedDot(-L,ForwardOuter.xyz);
    if(!isfinite(nl)||nl<=0.f||!isfinite(mu)||mu<=ForwardOuter.w)return;
    float cone=cubic(saturate((mu-ForwardOuter.w)/(IntensityInner.w-ForwardOuter.w)));
    float nearFade=cubic(saturate((distance-.25f)/.25f));
    float rangeFade=saturate(1.f-d2/range2);
    precise float attenuation=(cone*nearFade*rangeFade*rangeFade*vis.x)/d2;
    float3 incident=min(IntensityInner.rgb*attenuation,8.f);
    if(!isfinite(attenuation)||attenuation<=0.f||!all(isfinite(incident))||!any(incident>0.f))return;
    float3 H=v+L;float len=sqrt(orderedDot(H,H));
    if(!isfinite(len)||len<=1e-9f)return;
    H/=len;float nh=saturate(orderedDot(n.xyz,H)),vh=saturate(orderedDot(v,H));
    float a=m.y*m.y,a2=a*a;
    float denom=nh*nh*(a2-1.f)+1.f;
    float D=a2/(Pi*denom*denom);
    float G=smith(nv,a2)*smith(nl,a2);
    float3 f0=.04f+(albedo.rgb-.04f)*m.z;
    float3 F=f0+(1.f-f0)*pow5(1.f-vh);
    float3 kd=(1.f-m.z)*(1.f-F);
    float3 diffuse=kd*albedo.rgb/Pi*nl;
    // NL is already included by the original direct specular convention.
    float3 spec=D*G*F/(4.f*nv);
    float3 added=(diffuse+spec)*incident;
    if(!all(isfinite(added))||any(added<0.f))return;
    added=min(added,64.f);
    Lane r=compose(raw.x,rawD.x,added.x);
    Lane g=compose(raw.y,rawD.y,added.y);
    Lane b=compose(raw.z,rawD.z,added.z);
    MaterialColor[id.xy]=asfloat(uint4(r.color,g.color,b.color,raw.w));
    DirectTarget[id.xy]=asfloat(uint4(r.direct,g.direct,b.direct,rawD.w));
}
