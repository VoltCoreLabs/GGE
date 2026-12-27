// Original GGE, MIT. Current owned spatial diffusion of the known skin
// thin-sheet direct share only; actual previous native material writer.
cbuffer SkinDiffusion : register(b0)
{
    float4 Projection;
    float4 ToLightStrength;
    float4 DirectRadiance;
    float4 AmbientIrradiance;
    uint4 ExtentReserved;
    float4 Diffusion; // positive metric radius or zero, reserved raw zero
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
Texture2D<float4> OwnedSkinRegion : register(t10);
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
    if(rawThree(m.x)&&rawZero(m.z)&&all(isfinite(skin))&&rawNN4(skin)&&all(skin<=1.f)&&normalOrZero3(skin.rgb)&&normalOrZero1(skin.w))return 3u;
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
float pow5(float x){float x2=x*x;return x2*x2*x;}
float3 pointAt(uint2 ip,float z)
{
    precise float2 uv=(float2(ip)+.5f)/float2(ExtentReserved.xy);
    precise float2 ndc=uv*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float2 xy=ndc*Projection.zw*z;
    return float3(xy,z);
}
bool validRegion(float4 a)
{
    return isfinite(a.x)&&a.x>=1.f&&a.x<=65535.f&&a.x==floor(a.x)&&rawZero(a.y)&&rawZero(a.z)&&rawOne(a.w);
}
struct SkinSample
{
    float3 position;
    float3 normal;
    float4 profile;
    float roughness;
    float3 share;
    uint region;
};
bool sampleSkin(uint2 ip,out SkinSample s)
{
    s.position=0.f;s.normal=0.f;s.profile=0.f;s.roughness=0.f;s.share=0.f;s.region=0u;
    float4 region=OwnedSkinRegion.Load(int3(ip,0));
    if(!validRegion(region))return false;
    float4 diag=BaselineDiagnostic.Load(int3(ip,0));
    float4 old=BaselineColor.Load(int3(ip,0)),base=Original.Load(int3(ip,0));
    float4 direct=BaselineDirect.Load(int3(ip,0)),ambient=BaselineAmbient.Load(int3(ip,0));
    if(!rawThree(diag.x)||!rawOne(diag.w)||!isfinite(diag.y)||abs(diag.y)>1.f||
       !isfinite(diag.z)||diag.z<.05f||diag.z>1.f||!baseValid(base)||!baseValid(old)||
       asuint(old.a)!=asuint(base.a)||!componentValid(direct,64.f)||!componentValid(ambient,64.f))return false;
    float4 m=OwnedMaterial.Load(int3(ip,0)),skin=OwnedSkinProfile.Load(int3(ip,0));
    float4 n=WorldNormal.Load(int3(ip,0)),albedo=OwnedAlbedo.Load(int3(ip,0));
    float d=DeviceDepth.Load(int3(ip,0));
    if(materialClass(m,skin)!=3u||rawZero(skin.w)||all((asuint(skin.rgb)&0x7fffffffu)==0u)||
       !normalValid(n)||!componentValid(albedo,1.f)||!depthValid(d))return false;
    float z=metricZ(d);
    if(!isfinite(z)||z<Projection.x||z>=Projection.y)return false;
    precise float3 v=viewAt(ip,z);
    precise float nv=min(orderedDot(n.xyz,v),1.f);
    float nl=clamp(orderedDot(n.xyz,ToLightStrength.xyz),-1.f,1.f);
    if(nv<.05f||abs(nv-diag.z)>.0001f||abs(nl-diag.y)>.0001f)return false;
    // Same literal old skin half-vector/Fresnel case. No synthetic source
    // energy and no use of full direct, ambient or specular as a blur input.
    float vh=1.f;
    float3 halfVector=v+ToLightStrength.xyz;float len=sqrt(orderedDot(halfVector,halfVector));
    if(diag.y>0.f && len>1e-9f)
    {
        float3 H=halfVector/len;vh=saturate(orderedDot(v,H));
    }
    float F=.04f+(1.f-.04f)*pow5(1.f-vh);
    float kd=1.f-F;
    float3 share=kd*albedo.rgb/Pi;
    share*=0.5f*skin.w*skin.rgb*abs(diag.y);
    share*=DirectRadiance.rgb;
    if(!all(isfinite(share))||!all(isfinite(pointAt(ip,z))))return false;
    s.position=pointAt(ip,z);s.normal=n.xyz;s.profile=skin;s.roughness=m.y;
    // Independently evaluated share may not exceed the actual old direct.
    s.share=clamp(share,0.f,direct.rgb);s.region=uint(region.x);
    return true;
}
void addTap(uint2 centerPixel,int2 offset,float weight,SkinSample center,
            inout float3 weighted,inout float3 lo,inout float3 hi,inout float total)
{
    int2 ip=int2(centerPixel)+offset;
    if(any(ip<0)||any(ip>=int2(ExtentReserved.xy)))return;
    SkinSample tap;if(!sampleSkin(uint2(ip),tap)||tap.region!=center.region||
        any(asuint(tap.profile)!=asuint(center.profile))||asuint(tap.roughness)!=asuint(center.roughness))return;
    float3 displacement=tap.position-center.position;
    float distance2=orderedDot(displacement,displacement);
    float plane=min(.015f,.1f*Diffusion.x);
    if(!isfinite(distance2)||distance2<=0.f||distance2>Diffusion.x*Diffusion.x||
       orderedDot(center.normal,tap.normal)<.98f||
       abs(orderedDot(center.normal,displacement))>plane||
       abs(orderedDot(tap.normal,displacement))>plane)return;
    weighted+=weight*(tap.share-center.share);
    lo=min(lo,tap.share);hi=max(hi,tap.share);total+=weight;
}
uint2 correctedLane(uint colorRaw,uint directRaw,float delta)
{
    if(!isfinite(delta)||abs(delta)<MinPositiveNormal)return uint2(colorRaw,directRaw);
    float oldDirect=asfloat(directRaw);
    float target=clamp(oldDirect+delta,0.f,64.f);
    float applied=target-oldDirect;
    if(abs(applied)<MinPositiveNormal)return uint2(colorRaw,directRaw);
    float change=ToLightStrength.w*applied;
    uint color=colorRaw;
    if(abs(change)>=MinPositiveNormal)color=asuint(clamp(asfloat(colorRaw)+change,0.f,64.f));
    return uint2(color,asuint(target));
}
[numthreads(8,8,1)]
void CSSkinDiffusion(uint3 id:SV_DispatchThreadID)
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
    OwnedSkinRegion.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    MaterialColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DirectTarget.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    AmbientTarget.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    uint4 color=asuint(BaselineColor.Load(int3(id.xy,0))),direct=asuint(BaselineDirect.Load(int3(id.xy,0)));
    uint4 ambient=asuint(BaselineAmbient.Load(int3(id.xy,0))),diag=asuint(BaselineDiagnostic.Load(int3(id.xy,0)));
    MaterialColor[id.xy]=asfloat(color);DirectTarget[id.xy]=asfloat(direct);
    AmbientTarget[id.xy]=asfloat(ambient);Diagnostic[id.xy]=asfloat(diag);
    if(!controlsValid()||!isfinite(Diffusion.x)||Diffusion.x<.005f||Diffusion.x>.5f||
       any((asuint(Diffusion.yzw)&0x7fffffffu)!=0u))return;
    SkinSample center;if(!sampleSkin(id.xy,center))return;
    float3 weighted=0.f,lo=center.share,hi=center.share;
    float total=4.f;
    // Exactly eight candidate endpoints, no clamped duplicates or inferred
    // intermediate occluders. Center/cardinals/diagonals weights 4/2/1.
    addTap(id.xy,int2(-1,0),2.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(1,0),2.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(0,-1),2.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(0,1),2.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(-1,-1),1.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(1,-1),1.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(-1,1),1.f,center,weighted,lo,hi,total);
    addTap(id.xy,int2(1,1),1.f,center,weighted,lo,hi,total);
    if(total<=4.f)return;
    float3 delta=clamp(center.share+weighted/total,lo,hi)-center.share;
    uint2 x=correctedLane(color.x,direct.x,delta.x);
    uint2 y=correctedLane(color.y,direct.y,delta.y);
    uint2 z=correctedLane(color.z,direct.z,delta.z);
    MaterialColor[id.xy]=asfloat(uint4(x.x,y.x,z.x,color.w));
    DirectTarget[id.xy]=asfloat(uint4(x.y,y.y,z.y,direct.w));
}
